//! AudioToolbox's C interface, as much more of it as the tests use, and the tests.

use std::ffi::{CString, c_void};
use std::process::ExitCode;

use plugframe::Plugin;
use plugframe_probe_mono::{GAIN, HOLD, ProbeMono, REMOTE_CONTROLLER, UNSAVED_TRACK};
use plugframe_test_host::Bundle;
use plugframe_test_host::audiotoolbox::{
    self, AudioUnit, AudioUnitGetParameter, AudioUnitGetProperty, AudioUnitInitialize,
    AudioUnitSetParameter, AudioUnitSetProperty, CFStringCreateWithCString, CLASS_INFO,
    CLASS_INFO_FROM_DOCUMENT, Component, GLOBAL_SCOPE, MusicDeviceMIDIEvent, OsStatus,
    StereoBuffers, Test, UTF8, Unit, class_info,
};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe Mono",
    clap_id: "dev.plugframe.probe.mono",
    au_unit: "aufx:PfMo:Pfrm",
};

/// AudioToolbox's `kAudioUnitProperty_StreamFormat`.
const STREAM_FORMAT: u32 = 8;
/// AudioToolbox's `kAudioUnitProperty_SupportedNumChannels`.
const SUPPORTED_NUM_CHANNELS: u32 = 13;
/// AudioToolbox's `kAudioUnitProperty_SetRenderCallback`.
const SET_RENDER_CALLBACK: u32 = 23;
/// AudioToolbox's `kAudioUnitProperty_ContextName`.
const CONTEXT_NAME: u32 = 25;
/// AudioToolbox's `kAudioUnitProperty_AudioUnitMIDIProtocol`.
const AUDIO_UNIT_MIDI_PROTOCOL: u32 = 64;
/// AudioToolbox's `kAudioUnitErr_InvalidProperty`.
const INVALID_PROPERTY: OsStatus = -10879;
/// CoreServices' `badComponentSelector`, of a call a unit's factory does not look up.
const NO_SUCH_CALL: OsStatus = -4;
/// AudioToolbox's `kAudioUnitScope_Input` and `kAudioUnitScope_Output`.
const INPUT_SCOPE: u32 = 1;
const OUTPUT_SCOPE: u32 = 2;
/// CoreAudio's `kAudioFormatLinearPCM`, and its flags of native floats, packed, a buffer for each channel.
const LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
const FLOATS_APART: u32 = 1 | 8 | 32;

/// CoreAudio's `AudioStreamBasicDescription`.
#[repr(C)]
#[derive(Default)]
struct StreamFormat {
    sample_rate: f64,
    format: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits_per_channel: u32,
    reserved: u32,
}

/// AudioToolbox's `AUChannelInfo`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct ChannelInfo {
    input: i16,
    output: i16,
}

/// AudioToolbox's `AURenderCallbackStruct`.
#[repr(C)]
struct RenderCallback {
    call: unsafe extern "C" fn(
        *mut c_void,
        *mut u32,
        *const c_void,
        u32,
        u32,
        *mut StereoBuffers,
    ) -> OsStatus,
    context: *mut c_void,
}

/// Sample `frame` of channel `channel` of a block of `frames`: the left rises over the block and the right falls.
fn sample(channel: usize, frame: usize, frames: usize) -> f32 {
    let step = if channel == 0 { frame } else { frames - frame };
    step as f32 / frames as f32
}

/// Feeds the unit `sample` in each of the element's two channels.
unsafe extern "C" fn feed(
    _context: *mut c_void,
    _flags: *mut u32,
    _time: *const c_void,
    _element: u32,
    frames: u32,
    buffers: *mut StereoBuffers,
) -> OsStatus {
    let frames = frames as usize;
    // SAFETY: the list is the element's, of the two channels set, whose memory the unit made for its callback holds
    // `frames` frames.
    unsafe {
        for (channel, buffer) in (*buffers).buffers.iter().enumerate() {
            let samples = std::slice::from_raw_parts_mut(buffer.data.cast::<f32>(), frames);
            for (frame, value) in samples.iter_mut().enumerate() {
                *value = sample(channel, frame, frames);
            }
        }
    }
    0
}

/// Sets `value` as the unit's `property` of element 0 of `scope`.
fn set<T>(unit: &Unit, property: u32, scope: u32, value: &T) {
    // SAFETY: the unit is alive, and the value is a local of the size given, which the unit copies.
    let status = unsafe {
        AudioUnitSetProperty(
            unit.raw(),
            property,
            scope,
            0,
            std::ptr::from_ref(value).cast(),
            size_of::<T>() as u32,
        )
    };
    assert_eq!(status, 0, "the AU takes property {property}");
}

/// Has `unit` process two channels at 48 kHz, which the host feeds `sample`.
fn take_stereo(unit: &Unit) {
    let format = StreamFormat {
        sample_rate: 48_000.0,
        format: LINEAR_PCM,
        flags: FLOATS_APART,
        bytes_per_packet: 4,
        frames_per_packet: 1,
        bytes_per_frame: 4,
        channels: 2,
        bits_per_channel: 32,
        reserved: 0,
    };
    for scope in [INPUT_SCOPE, OUTPUT_SCOPE] {
        set(unit, STREAM_FORMAT, scope, &format);
    }
    let callback = RenderCallback {
        call: feed,
        context: std::ptr::null_mut(),
    };
    set(unit, SET_RENDER_CALLBACK, INPUT_SCOPE, &callback);
}

/// The channels the unit says it takes.
fn supported_channels(unit: &Unit) -> Vec<ChannelInfo> {
    let mut info = [ChannelInfo::default(); 8];
    let mut size = size_of_val(&info) as u32;
    // SAFETY: the unit is alive, and the room and its size are locals.
    let status = unsafe {
        AudioUnitGetProperty(
            unit.raw(),
            SUPPORTED_NUM_CHANNELS,
            GLOBAL_SCOPE,
            0,
            info.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    assert_eq!(status, 0, "the AU says which channels it takes");
    info[..size as usize / size_of::<ChannelInfo>()].to_vec()
}

fn a_stereo_stream_is_processed_channel_by_channel_though_mono_alone_is_reported(
    component: Component,
) {
    const MONO: ChannelInfo = ChannelInfo {
        input: 1,
        output: 1,
    };
    let unit = Unit::open(component);
    assert_eq!(supported_channels(&unit), [MONO]);
    take_stereo(&unit);
    // SAFETY: the unit is alive.
    assert_eq!(unsafe { AudioUnitInitialize(unit.raw()) }, 0);
    assert_eq!(supported_channels(&unit), [MONO]);

    for (id, value) in [(GAIN.index(), -6.0), (HOLD.index(), 1.0)] {
        let id = ProbeMono::PARAMETERS[id].numeric_id();
        // SAFETY: the unit is alive.
        let status = unsafe { AudioUnitSetParameter(unit.raw(), id, GLOBAL_SCOPE, 0, value, 0) };
        assert_eq!(status, 0, "the AU takes the parameter");
    }
    let gain = 10f32.powf(-6.0 / 20.0);
    // The left goes on up to the block's highest sample, its last, and the right, which starts at its own, stays there.
    let [left, right] = unit.outputs();
    let frames = left.len();
    for frame in 0..frames {
        let expected = [sample(0, frame, frames), sample(1, 0, frames)].map(|held| held * gain);
        for (output, expected) in [left[frame], right[frame]].into_iter().zip(expected) {
            assert!(
                (output - expected).abs() < 1e-5,
                "frame {frame}: {output} is not {expected}"
            );
        }
    }
}

/// The runner finds the unit by the type of `BUNDLE`, an effect's.
fn an_effect_s_unit_of_a_plugin_that_takes_midi_takes_none(component: Component) {
    let unit = Unit::new(component);
    // SAFETY: the unit is alive.
    let status =
        unsafe { MusicDeviceMIDIEvent(unit.raw(), 0xB0, u32::from(REMOTE_CONTROLLER), 127, 0) };
    assert_eq!(status, NO_SUCH_CALL);
    let mut protocol = 0i32;
    let mut size = size_of::<i32>() as u32;
    // SAFETY: the unit is alive; the property is an `SInt32`, of the size given.
    let status = unsafe {
        AudioUnitGetProperty(
            unit.raw(),
            AUDIO_UNIT_MIDI_PROTOCOL,
            GLOBAL_SCOPE,
            0,
            (&raw mut protocol).cast(),
            &raw mut size,
        )
    };
    assert_eq!(status, INVALID_PROPERTY);
}

/// An `AudioUnitParameterEvent` of the ramped kind.
#[repr(C)]
struct Ramp {
    scope: u32,
    element: u32,
    parameter: u32,
    event_type: u32,
    start: i32,
    duration: u32,
    from: f32,
    to: f32,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioUnitScheduleParameters(unit: AudioUnit, events: *const Ramp, count: u32) -> OsStatus;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

/// A render's frames, as `Unit::render` renders.
const FRAMES: i32 = 512;

/// Schedules a ramp of the parameter at `index` in the next render, as a host does for each render it spans.
fn ramp(unit: &Unit, index: usize, start: i32, duration: u32, (from, to): (f32, f32)) {
    const RAMPED: u32 = 2;
    let event = Ramp {
        scope: GLOBAL_SCOPE,
        element: 0,
        parameter: ProbeMono::PARAMETERS[index].numeric_id(),
        event_type: RAMPED,
        start,
        duration,
        from,
        to,
    };
    // SAFETY: the unit is alive, and the event is a local.
    let status = unsafe { AudioUnitScheduleParameters(unit.raw(), &raw const event, 1) };
    assert_eq!(status, 0, "the AU takes the ramp");
}

/// The next render's gain in dB at each frame, heard on the right channel, whose input is nowhere 0.
fn heard_gains(unit: &Unit) -> Vec<f32> {
    let [_, right] = unit.outputs();
    let frames = right.len();
    (0..frames)
        .map(|frame| 20.0 * (right[frame] / sample(1, frame, frames)).log10())
        .collect()
}

fn a_ramp_is_followed_across_renders_and_its_end_holds(component: Component) {
    /// AudioToolbox's `kAudioUnitProperty_MaximumFramesPerSlice`.
    const MAXIMUM_FRAMES: u32 = 14;
    const START: i32 = 100;
    const DURATION: u32 = 600;
    const FROM: f32 = -12.0;
    const TO: f32 = 12.0;
    /// How far the line moves in the 32 frames a step has where a render has at most 512, and a rounding.
    const STEP: f32 = (TO - FROM) / DURATION as f32 * 32.0 + 1e-3;
    let unit = Unit::open(component);
    take_stereo(&unit);
    set(&unit, MAXIMUM_FRAMES, GLOBAL_SCOPE, &(FRAMES as u32));
    // SAFETY: the unit is alive.
    assert_eq!(unsafe { AudioUnitInitialize(unit.raw()) }, 0);
    let mut heard = Vec::new();
    for render in 0..2 {
        let start = START - render * FRAMES;
        ramp(&unit, GAIN.index(), start, DURATION, (FROM, TO));
        heard.extend(heard_gains(&unit));
    }
    heard.extend(heard_gains(&unit));
    for (frame, &gain) in (0..).zip(&heard) {
        let part = (frame - START) as f32 / DURATION as f32;
        let line = if frame < START {
            0.0
        } else {
            FROM + (TO - FROM) * part.min(1.0)
        };
        // Each value holds to the next step, so what is heard lags behind the line, which rises.
        assert!(
            (-1e-3..STEP).contains(&(line - gain)),
            "frame {frame}: {gain} dB, the line at {line} dB"
        );
    }
}

/// The value of the parameter at `index`, as the host reads it.
fn value(unit: &Unit, index: usize) -> f32 {
    let mut value = 0.0;
    // SAFETY: the unit is alive, and the value is a local.
    let status = unsafe {
        AudioUnitGetParameter(
            unit.raw(),
            ProbeMono::PARAMETERS[index].numeric_id(),
            GLOBAL_SCOPE,
            0,
            &raw mut value,
        )
    };
    assert_eq!(status, 0, "the AU gives the parameter");
    value
}

/// The unit is left to the most frames it takes, which are more than the render's.
fn a_ramp_the_host_stops_scheduling_leaves_the_value_its_last_render_reached(component: Component) {
    const RENDERS: u32 = 4;
    const TO: f32 = 12.0;
    let unit = Unit::open(component);
    take_stereo(&unit);
    // SAFETY: the unit is alive.
    assert_eq!(unsafe { AudioUnitInitialize(unit.raw()) }, 0);
    let duration = FRAMES as u32 * RENDERS;
    ramp(&unit, GAIN.index(), 0, duration, (0.0, TO));
    ramp(&unit, HOLD.index(), 0, duration, (0.0, 1.0));
    let _ = unit.outputs();
    let reached = TO / RENDERS as f32;
    let given = value(&unit, GAIN.index());
    assert!((given - reached).abs() < 1e-3, "{given} is not {reached}");
    assert_eq!(value(&unit, HOLD.index()), 0.0);
    for gain in heard_gains(&unit) {
        assert!((gain - reached).abs() < 1e-3, "{gain} is not {reached}");
    }
}

fn an_event_scheduled_after_a_ramp_at_its_end_s_frame_has_the_last_word(component: Component) {
    const IMMEDIATE: u32 = 1;
    const LAST: f32 = -6.0;
    let unit = Unit::open(component);
    take_stereo(&unit);
    // SAFETY: the unit is alive.
    assert_eq!(unsafe { AudioUnitInitialize(unit.raw()) }, 0);
    let end = FRAMES / 2;
    ramp(&unit, GAIN.index(), 0, end as u32, (0.0, 12.0));
    // An immediate event's offset is where a ramp's start is, and its value where a ramp's duration is.
    let event = Ramp {
        scope: GLOBAL_SCOPE,
        element: 0,
        parameter: ProbeMono::PARAMETERS[GAIN.index()].numeric_id(),
        event_type: IMMEDIATE,
        start: end,
        duration: LAST.to_bits(),
        from: 0.0,
        to: 0.0,
    };
    // SAFETY: the unit is alive, and the event is a local.
    let status = unsafe { AudioUnitScheduleParameters(unit.raw(), &raw const event, 1) };
    assert_eq!(status, 0, "the AU takes the event");
    for (frame, gain) in heard_gains(&unit)
        .into_iter()
        .enumerate()
        .skip(end as usize)
    {
        assert!((gain - LAST).abs() < 1e-3, "frame {frame}: {gain} dB");
    }
    assert_eq!(value(&unit, GAIN.index()), LAST);
}

fn a_plugin_that_panics_as_it_is_saved_gives_the_host_an_error_and_no_class_info(
    component: Component,
) {
    let unit = Unit::new(component);
    let on_track = |name: &str| {
        let name = CString::new(name).expect("a name holds no nul");
        // SAFETY: the text is nul-terminated and outlives the call.
        let name = unsafe { CFStringCreateWithCString(std::ptr::null(), name.as_ptr(), UTF8) };
        set(&unit, CONTEXT_NAME, GLOBAL_SCOPE, &name);
        // SAFETY: released once, after its last use; the unit holds its own.
        unsafe { CFRelease(name) };
    };
    for property in [CLASS_INFO, CLASS_INFO_FROM_DOCUMENT] {
        on_track(UNSAVED_TRACK);
        let status = class_info(&unit, property).expect_err("the AU could not save the plugin");
        assert_ne!(status, 0, "property {property}");
        on_track("Vocals");
        let info = class_info(&unit, property).expect("the AU gives its class info");
        // SAFETY: the host's own, released once.
        unsafe { CFRelease(info) };
    }
}

fn a_ramp_of_a_switch_jumps_at_its_end(component: Component) {
    const DURATION: usize = 400;
    let unit = Unit::open(component);
    take_stereo(&unit);
    // SAFETY: the unit is alive.
    assert_eq!(unsafe { AudioUnitInitialize(unit.raw()) }, 0);
    ramp(&unit, HOLD.index(), 0, DURATION as u32, (0.0, 1.0));
    let [_, right] = unit.outputs();
    let frames = right.len();
    for (frame, &output) in right.iter().enumerate() {
        // Held, the right channel is at its first sample, the highest.
        let expected = sample(1, if frame < DURATION { frame } else { 0 }, frames);
        assert_eq!(output, expected, "frame {frame}");
    }
}

const TESTS: &[Test] = &[
    (
        "a_stereo_stream_is_processed_channel_by_channel_though_mono_alone_is_reported",
        a_stereo_stream_is_processed_channel_by_channel_though_mono_alone_is_reported,
    ),
    (
        "an_effect_s_unit_of_a_plugin_that_takes_midi_takes_none",
        an_effect_s_unit_of_a_plugin_that_takes_midi_takes_none,
    ),
    (
        "a_ramp_is_followed_across_renders_and_its_end_holds",
        a_ramp_is_followed_across_renders_and_its_end_holds,
    ),
    (
        "a_ramp_of_a_switch_jumps_at_its_end",
        a_ramp_of_a_switch_jumps_at_its_end,
    ),
    (
        "a_ramp_the_host_stops_scheduling_leaves_the_value_its_last_render_reached",
        a_ramp_the_host_stops_scheduling_leaves_the_value_its_last_render_reached,
    ),
    (
        "an_event_scheduled_after_a_ramp_at_its_end_s_frame_has_the_last_word",
        an_event_scheduled_after_a_ramp_at_its_end_s_frame_has_the_last_word,
    ),
    (
        "a_plugin_that_panics_as_it_is_saved_gives_the_host_an_error_and_no_class_info",
        a_plugin_that_panics_as_it_is_saved_gives_the_host_an_error_and_no_class_info,
    ),
];

/// # Safety
///
/// As `audiotoolbox::run`'s: no other thread runs as it is called.
pub unsafe fn run() -> ExitCode {
    // SAFETY: the caller's.
    unsafe { audiotoolbox::run(&BUNDLE, env!("CARGO_PKG_NAME"), TESTS, || {}) }
}
