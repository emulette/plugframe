//! The instance as the glue holds it: making and freeing it, processing, latency and tail, and the state.

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char, c_void};
use std::mem::offset_of;
use std::ptr;
use std::rc::Rc;
use std::slice;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::ThreadId;

use plugframe::wrapper::{MAX_CHANNELS, MainTimer, NOTICE_PERIOD, Restored};
use plugframe::{
    Editor, FrameRate, Notice, Role, StateKind, Tail, TimeSignature, Timecode, Transport, logging,
    panics,
};

use super::layout::{self, PF_LAYOUT_NONE};
use crate::errors;
use crate::glued::{Glue, Glued};

/// The version of these functions and their types, which the C++ glue names when it links: a glue of another version
/// does not link with this library.
#[unsafe(no_mangle)]
pub extern "C" fn plugframe_glue_abi_11() {}

/// One instance, as the glue holds it, with the glue's edit callbacks for its editor.
pub struct PfPlugin {
    glued: Box<dyn Glued>,
    /// The glue's edit callbacks, which the context outside the editor shares: once the instance is freed they are
    /// gone, and an edit through a context the plugin kept reaches nothing.
    pub(crate) edits: Rc<Cell<Option<PfEdits>>>,
    /// The plugin's editor, made as the host first asks for it and kept while the instance lives, so that each window
    /// opens as the last was left; on the host's main thread alone.
    editor: RefCell<Option<Box<dyn Editor>>>,
    /// The frames of the clip an AudioSuite render is yet to give the processor ahead of its first window: as many as
    /// its latency. On the render's thread alone.
    pub(crate) unprimed: AtomicU32,
}

impl PfPlugin {
    pub(crate) fn glued(&self) -> &dyn Glued {
        self.glued.as_ref()
    }

    /// Runs `use_editor` on the plugin's editor, made the first time; `None` for a plugin without one.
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
    /// The host gives `beats`, `bar_start`, the loop's quarter notes.
    pub has_beats: bool,
    /// The host gives `bar_start`.
    pub has_bar_start: bool,
    /// The host gives `loop_start` and `loop_end`.
    pub has_loop_range: bool,
    /// The time signature; 0 when the host gives none.
    pub time_signature_numerator: u32,
    /// The note value of a beat, as the 8 of 6/8; 0 when the host gives none.
    pub time_signature_denominator: u32,
    /// The musical position of the block's first frame, in quarter notes.
    pub beats: f64,
    /// Where the bar the block starts in began, in quarter notes.
    pub bar_start: f64,
    /// The loop's start and end, in quarter notes, when the host is set to loop.
    pub loop_start: f64,
    /// The loop's end, in quarter notes, when `has_loop_range`.
    pub loop_end: f64,
}

/// The sub-frames a frame of `Timecode::start` counts.
const SUBFRAMES: i64 = 80;

// The C header asserts the same layouts, so that a field changed on one side only stops the build.
const _: () = assert!(size_of::<PfBytes>() == 16 && offset_of!(PfBytes, len) == 8);
const _: () = assert!(
    size_of::<PfEdits>() == 32
        && offset_of!(PfEdits, begin) == 8
        && offset_of!(PfEdits, perform) == 16
        && offset_of!(PfEdits, end) == 24
);
const _: () = assert!(
    size_of::<PfTransport>() == 80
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
        && offset_of!(PfTransport, time_signature_numerator) == 40
        && offset_of!(PfTransport, time_signature_denominator) == 44
        && offset_of!(PfTransport, beats) == 48
        && offset_of!(PfTransport, bar_start) == 56
        && offset_of!(PfTransport, loop_start) == 64
        && offset_of!(PfTransport, loop_end) == 72
);

/// A new instance of `P` for the glue, which frees it with `plugframe_free`; logging starts, as `format`. Null when
/// the plugin's `new` or `initial_values` panics: the host fails to make the instance rather than stopping.
///
/// # Safety
///
/// `format` is a nul-terminated string.
pub unsafe fn new<P: plugframe::Plugin>(format: *const c_char) -> *mut PfPlugin {
    // SAFETY: the caller passes a nul-terminated string.
    let format = unsafe { CStr::from_ptr(format) };
    logging::init::<P>(&format.to_string_lossy());
    panics::caught(ptr::null_mut(), || {
        Box::into_raw(Box::new(PfPlugin {
            glued: Box::new(Glue::<P>::new()),
            edits: Rc::default(),
            editor: RefCell::new(None),
            unprimed: AtomicU32::new(0),
        }))
    })
}

/// Frees an instance; null, from a `plugframe_new` that failed, frees nothing.
///
/// # Safety
///
/// `plugin` comes from `plugframe_new`, and nothing uses it after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_free(plugin: *mut PfPlugin) {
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
/// latency; whether it could. Not called during `plugframe_process`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_restart(plugin: *const PfPlugin) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.restart()
    })
}

/// Gives the callbacks the editor's edits reach the host by.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `edits` may be called until the instance is freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_set_edits(plugin: *const PfPlugin, edits: PfEdits) {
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
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_set_bypass(plugin: *const PfPlugin, bypassed: bool) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        parameters.set_plain(parameters.bypass_index(), f64::from(u8::from(bypassed)));
    });
}

/// Sets up processing for the main input and output in the layout numbered `layout`, and the key in the one numbered
/// `key`, `PF_LAYOUT_NONE` keeping the key's layout, in blocks of up to `max_frames`; whether the plugin takes the
/// layouts and can run so. Not called during `plugframe_process`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_prepare(
    plugin: *const PfPlugin,
    sample_rate: f64,
    layout: u32,
    key: u32,
    max_frames: u32,
) -> bool {
    panics::caught(false, || {
        let Some(layout) = layout::layout(layout) else {
            return false;
        };
        let key = match key {
            PF_LAYOUT_NONE => None,
            key => match layout::layout(key) {
                Some(key) => Some(key),
                None => return false,
            },
        };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.prepare(sample_rate, layout, key, max_frames as usize)
    })
}

/// Ends processing until it is set up again. Not called during `plugframe_process`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_stop(plugin: *const PfPlugin) {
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
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_reset(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.reset();
    });
}

/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_set_offline(plugin: *const PfPlugin, offline: bool) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.set_offline(offline);
    });
}

/// What `plugframe_set_role` takes.
pub const PF_ROLE_AUDIOSUITE: u32 = 1;

/// Tells the plugin what the instance is to its host, before processing is set up or the editor opens: `role` is
/// `PF_ROLE_AUDIOSUITE`. An AudioSuite instance processes offline from then, its blocks neither
/// playing nor at a position, whatever the transport the glue gives: each clip starts over as its pass does.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_set_role(plugin: *const PfPlugin, role: u32) {
    panics::caught((), || {
        let role = match role {
            PF_ROLE_AUDIOSUITE => Role::AudioSuite,
            _ => return,
        };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.set_role(role);
    });
}

/// Holds the key input's `channels` channels for the block, copied out before the outputs are written, which a host
/// may give the key's buffers as: none for a null `key` or no channels. Allocates nothing.
///
/// # Safety
///
/// `key` is null or holds `channels` pointers, each to `frames` readable samples.
unsafe fn hold_key(glued: &dyn Glued, key: *const *const f32, channels: u32, frames: usize) {
    if key.is_null() || channels == 0 {
        glued.hold_key(None);
        return;
    }
    let mut channels_key: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
    let count = (channels as usize).min(MAX_CHANNELS);
    for (channel, samples) in channels_key.iter_mut().enumerate().take(count) {
        // SAFETY: the caller passes `channels` pointers, each to `frames` samples, which nothing writes while the
        // slices live: they end with this call.
        *samples = unsafe { slice::from_raw_parts(*key.add(channel), frames) };
    }
    glued.hold_key(Some(&channels_key[..count]));
}

/// Holds the key's `key_channels` channels, if any, then copies each input channel to its output, unless they are the
/// same, and processes the outputs in place. Allocates nothing.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `inputs` and `outputs` hold `channels` pointers, each to `frames`
/// samples, the outputs writable and not overlapping another output; `key` is null or holds `key_channels` pointers,
/// each to `frames` samples.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_process(
    plugin: *const PfPlugin,
    inputs: *const *const f32,
    outputs: *const *mut f32,
    channels: u32,
    frames: u32,
    key: *const *const f32,
    key_channels: u32,
    transport: PfTransport,
) {
    panics::caught((), || {
        let channels = (channels as usize).min(MAX_CHANNELS);
        let frames = frames as usize;
        if frames == 0 || inputs.is_null() || outputs.is_null() {
            // SAFETY: the caller passes a live instance.
            unsafe { glued(plugin) }.apply_changes();
            return;
        }
        // SAFETY: the caller passes a live instance, and `key_channels` pointers to `frames` samples or a null `key`.
        unsafe { hold_key(glued(plugin), key, key_channels, frames) };
        let mut buffers: [&mut [f32]; MAX_CHANNELS] =
            std::array::from_fn(|_| <&mut [f32]>::default());
        for (channel, samples) in buffers.iter_mut().enumerate().take(channels) {
            // SAFETY: the caller passes `channels` pointers each.
            let (from, to) = unsafe { (*inputs.add(channel), *outputs.add(channel)) };
            if from != to.cast_const() {
                // SAFETY: both point to `frames` samples; an input and its output do not overlap unless they are the
                // same, which is skipped.
                unsafe { ptr::copy_nonoverlapping(from, to, frames) };
            }
            // SAFETY: the output holds `frames` writable samples, and nothing else refers to it while the slice lives.
            *samples = unsafe { slice::from_raw_parts_mut(to, frames) };
        }
        let transport = Transport {
            playing: transport.playing,
            recording: transport.recording,
            looping: transport.looping,
            position: transport.has_position.then_some(transport.position),
            tempo: (transport.tempo > 0.0).then_some(transport.tempo),
            beats: transport.has_beats.then_some(transport.beats),
            bar_start: transport.has_bar_start.then_some(transport.bar_start),
            time_signature: (transport.time_signature_numerator > 0
                && transport.time_signature_denominator > 0)
                .then_some(TimeSignature {
                    numerator: transport.time_signature_numerator,
                    denominator: transport.time_signature_denominator,
                }),
            loop_range: transport
                .has_loop_range
                .then_some((transport.loop_start, transport.loop_end)),
            timecode: (transport.timecode_frames > 0).then(|| Timecode {
                rate: FrameRate {
                    frames_per_second: transport.timecode_frames,
                    pulled_down: transport.timecode_pulled_down,
                    drop: transport.timecode_drop,
                },
                start: transport.timecode_start * SUBFRAMES,
            }),
        };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.process(&mut buffers[..channels], transport);
    });
}

/// The number of the layout of a clip of `channels` channels, as a host that tells only how many gives it: the first of
/// the plugin's `LAYOUTS` with as many; `PF_LAYOUT_NONE` where none has.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_layout_of(plugin: *const PfPlugin, channels: u32) -> u32 {
    panics::caught(PF_LAYOUT_NONE, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }
            .layout_of(channels as usize)
            .map_or(PF_LAYOUT_NONE, layout::number)
    })
}

/// The number of the main input's and output's layout: the plugin's default until `plugframe_prepare` sets up another.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_layout(plugin: *const PfPlugin) -> u32 {
    panics::caught(PF_LAYOUT_NONE, || {
        // SAFETY: the caller passes a live instance.
        layout::number(unsafe { glued(plugin) }.layout())
    })
}

/// On the audio thread, after `plugframe_process`: how far the processor lowered the gain over the block, at most, in
/// decibels: 0 for none, 6 for a gain 6 dB down.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_gain_reduction(plugin: *const PfPlugin) -> f32 {
    panics::caught(0.0, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.gain_reduction()
    })
}

/// The latency the host was last told, in samples.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_latency(plugin: *const PfPlugin) -> u32 {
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
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_tail(plugin: *const PfPlugin) -> i64 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        tail_samples(unsafe { glued(plugin) }.tail())
    })
}

/// `tail` in samples, -1 for an infinite one.
fn tail_samples(tail: Tail) -> i64 {
    match tail {
        Tail::None => 0,
        Tail::Samples(samples) => i64::from(samples),
        Tail::Infinite => -1,
    }
}

/// The state to save: a preset's if `preset`, otherwise the project's.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_save(plugin: *const PfPlugin, preset: bool) -> PfBytes {
    let empty = PfBytes {
        data: ptr::null_mut(),
        len: 0,
    };
    panics::caught(empty, || {
        // SAFETY: the caller passes a live instance.
        let bytes = unsafe { glued(plugin) }.save(kind(preset));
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
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_bytes_free(bytes: PfBytes) {
    panics::caught((), || {
        if bytes.data.is_null() {
            return;
        }
        // SAFETY: the caller hands back the boxed slice `plugframe_save` made, once.
        drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(bytes.data, bytes.len)) });
    });
}

/// What `plugframe_restore` changed: nothing, the bytes not a state plugframe saved; the whole state; or the parameters
/// alone, the plugin not taking back its own part.
pub const PF_RESTORED_NOTHING: u32 = 0;
pub const PF_RESTORED_ALL: u32 = 1;
pub const PF_RESTORED_PARAMETERS: u32 = 2;

/// Takes back a saved state: what it changed, `PF_RESTORED_*`. Unless it is `PF_RESTORED_NOTHING`, the glue tells its
/// host the parameters' values, and the latency if `plugframe_update_latency` says it changed; unless it is
/// `PF_RESTORED_ALL`, the glue reports an error to its host.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `data` holds `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_restore(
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
        match unsafe { glued(plugin) }.restore(bytes, kind(preset)) {
            Restored::Nothing(_) => PF_RESTORED_NOTHING,
            Restored::Parameters(Ok(())) => PF_RESTORED_ALL,
            Restored::Parameters(Err(_)) => PF_RESTORED_PARAMETERS,
        }
    })
}

/// Whether taking back the `len` bytes at `data`, a project's state `plugframe_save` gave, as a preset would leave the
/// parameters and the plugin's settings as they are: AAX's Compare of a .tfx preset, which holds a project's state.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`, and `data` points to `len` readable bytes or is null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_matches_as_preset(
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
        unsafe { glued(plugin) }.matches_as_preset(bytes)
    })
}

/// The tail in samples processing set up at `sample_rate` in `layout` would have, before it is, as an AudioSuite host
/// asks; -1 for an infinite one, 0 for no layout.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_tail_at(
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

/// On the host's main thread: notes the tail now as the one the host is told of; whether it changed, which the glue
/// tells its host.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_update_tail(plugin: *const PfPlugin) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.update_tail()
    })
}

/// What `plugframe_take_notices` gives: the plugin's latency, its tail, or its state beside its parameters changed.
pub const PF_NOTICE_LATENCY: u32 = 1;
pub const PF_NOTICE_TAIL: u32 = 2;
pub const PF_NOTICE_STATE: u32 = 4;

/// On the host's main thread: the notices the plugin gave since the last call, each once, as `PF_NOTICE_*` bits; none
/// are left. The glue tells its host of them, the latency through `plugframe_update_latency`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_take_notices(plugin: *const PfPlugin) -> u32 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        let notices = unsafe { glued(plugin) }.take_notices();
        notices.iter().fold(0, |bits, notice| {
            bits | match notice {
                Notice::Latency => PF_NOTICE_LATENCY,
                Notice::Tail => PF_NOTICE_TAIL,
                Notice::State => PF_NOTICE_STATE,
                _ => 0,
            }
        })
    })
}

/// A timer on the host's main thread, from `plugframe_timer_start` to `plugframe_timer_stop`.
pub struct PfTimer {
    _timer: MainTimer,
    /// The thread it was made on, which it fires on.
    thread: ThreadId,
}

/// The thread the first timer was made on, taken for the host's main thread, which a format may not name: AAX does
/// not say which thread makes and destroys its data model.
static TIMER_THREAD: OnceLock<ThreadId> = OnceLock::new();
/// A timer was made off the first timer's thread, and the host was told so in the log.
static STARTED_ELSEWHERE: AtomicBool = AtomicBool::new(false);
/// A timer was stopped off its own thread, and the host was told so in the log.
static STOPPED_ELSEWHERE: AtomicBool = AtomicBool::new(false);

/// Whether this thread is not `first`'s, setting `first` to it where none was.
fn elsewhere(first: &OnceLock<ThreadId>) -> bool {
    let current = std::thread::current().id();
    *first.get_or_init(|| current) != current
}

/// Logs `message` the first time `logged` is set, once in the process's life.
fn log_once(logged: &AtomicBool, message: &str) {
    if !logged.swap(true, Ordering::Relaxed) {
        log::warn!("{message}");
    }
}

/// Calls `tick` with `context` every few tens of milliseconds on this thread, the host's main thread, as it runs its
/// run loop or dispatches its messages, until `plugframe_timer_stop` on this thread; a tick that comes within a tick is
/// skipped. Null where the system makes no timer, or `tick` is null. The first timer made on a thread other than the
/// first timer's, taken for the host's main thread, is logged.
///
/// # Safety
///
/// `tick` may be called with `context` on this thread until `plugframe_timer_stop` is called on it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_timer_start(
    context: *mut c_void,
    tick: Option<extern "C" fn(*mut c_void)>,
) -> *mut PfTimer {
    panics::caught(ptr::null_mut(), || {
        let Some(tick) = tick else {
            return ptr::null_mut();
        };
        if elsewhere(&TIMER_THREAD) {
            log_once(&STARTED_ELSEWHERE, errors::TIMER_STARTED_ELSEWHERE);
        }
        MainTimer::start(NOTICE_PERIOD, Box::new(move || tick(context))).map_or(
            ptr::null_mut(),
            |timer| {
                Box::into_raw(Box::new(PfTimer {
                    _timer: timer,
                    thread: std::thread::current().id(),
                }))
            },
        )
    })
}

/// Stops the timer: its tick is not called again. Null stops nothing. The first timer stopped on a thread other than
/// its own is logged.
///
/// # Safety
///
/// `timer` comes from `plugframe_timer_start` on this thread, and nothing uses it after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_timer_stop(timer: *mut PfTimer) {
    panics::caught((), || {
        if !timer.is_null() {
            // SAFETY: the caller hands back the timer `plugframe_timer_start` made, once.
            let timer = unsafe { Box::from_raw(timer) };
            if timer.thread != std::thread::current().id() {
                log_once(&STOPPED_ELSEWHERE, errors::TIMER_STOPPED_ELSEWHERE);
            }
            drop(timer);
        }
    });
}

/// Notes the latency the parameters give now; whether it changed.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_update_latency(plugin: *const PfPlugin) -> bool {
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
            panic!("{}", crate::errors::TEST_PANICKED)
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
            let plugin = new::<Panicking>(c"test".as_ptr());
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
            time_signature_numerator: 4,
            time_signature_denominator: 4,
            beats: 0.0,
            bar_start: 0.0,
            loop_start: 0.0,
            loop_end: 0.0,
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
            let plugin = new::<Delayed>(c"test".as_ptr());
            plugframe_set_role(plugin, PF_ROLE_AUDIOSUITE);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                PF_LAYOUT_NONE,
                4_096
            ));
            for _ in 0..4 {
                plugframe_process(
                    plugin,
                    [input.as_ptr()].as_ptr(),
                    [output.as_mut_ptr()].as_ptr(),
                    1,
                    BLOCK as u32,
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
            let plugin = new::<Keyed>(c"test".as_ptr());
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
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
                    [out].as_ptr(),
                    1,
                    BLOCK as u32,
                    key,
                    key_channels,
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
            Err(crate::errors::TEST_STATE_REFUSED.into())
        }
    }

    #[test]
    fn a_state_the_plugin_refuses_says_the_parameters_took_its_values() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; the state's
        // bytes are freed after the last restore of them.
        unsafe {
            let plugin = new::<Refusing>(c"test".as_ptr());
            glued(plugin).parameters().set_plain(0usize, 3.0);
            let saved = plugframe_save(plugin, false);
            glued(plugin).parameters().set_plain(0usize, 0.0);
            assert_eq!(
                plugframe_restore(plugin, saved.data, saved.len, false),
                PF_RESTORED_PARAMETERS
            );
            assert_eq!(glued(plugin).parameters().plain(0usize), 3.0);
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
            let plugin = new::<Surround>(c"test".as_ptr());
            assert_eq!(plugframe_layout(plugin), number(Stereo));
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                number(Surround51),
                number(Surround51),
                512
            ));
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                number(Stereo),
                number(Mono),
                512
            ));
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                number(Surround51),
                PF_LAYOUT_NONE,
                512
            ));
            assert_eq!(plugframe_layout(plugin), number(Surround51));
            assert!(!plugframe_prepare(
                plugin,
                48_000.0,
                number(Surround71),
                PF_LAYOUT_NONE,
                512
            ));
            assert!(!plugframe_prepare(
                plugin,
                48_000.0,
                number(Stereo),
                number(Surround71),
                512
            ));
            assert!(!plugframe_prepare(
                plugin,
                48_000.0,
                PF_LAYOUT_NONE,
                PF_LAYOUT_NONE,
                512
            ));
            plugframe_free(plugin);
        }
    }

    /// The notifier the last `Ringing` was given.
    static RINGING: std::sync::Mutex<Option<plugframe::HostNotifier>> = std::sync::Mutex::new(None);

    /// A tail of a second at whatever sample rate; it keeps its notifier in `RINGING`.
    struct Ringing;

    impl Plugin for Ringing {
        const NAME: &'static str = "Ringing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Delaying;

        fn new() -> Self {
            Ringing
        }

        fn set_host_notifier(&self, notifier: plugframe::HostNotifier) {
            if let Ok(mut kept) = RINGING.lock() {
                *kept = Some(notifier);
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Delaying, PluginError> {
            Ok(Delaying)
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
            let plugin = new::<Looking>(c"test".as_ptr());
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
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

    #[test]
    fn the_glue_takes_the_notices_and_the_tail_before_processing_is_set_up() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Ringing>(c"test".as_ptr());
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
                .lock()
                .ok()
                .and_then(|kept| kept.clone())
                .expect(crate::errors::TEST_NOTIFIER_GIVEN);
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
            plugframe_free(plugin);
        }
    }

    #[test]
    fn a_thread_other_than_the_first_timers_is_elsewhere() {
        let first = OnceLock::new();
        assert!(!elsewhere(&first), "the first timer's thread is the first");
        assert!(!elsewhere(&first));
        let other = std::thread::scope(|scope| {
            scope
                .spawn(|| elsewhere(&first))
                .join()
                .expect(crate::errors::TEST_THREAD_ENDS)
        });
        assert!(other);
    }
}
