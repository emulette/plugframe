//! AudioToolbox's C interface, as much more of it as the tests use, and the tests.

use std::ffi::c_void;
use std::process::ExitCode;

use plugframe::Plugin;
use plugframe_probe_mono::{GAIN, HOLD, ProbeMono, REMOTE_CONTROLLER};
use plugframe_test_host::Bundle;
use plugframe_test_host::audiotoolbox::{
    self, AudioUnitGetProperty, AudioUnitInitialize, AudioUnitSetParameter, AudioUnitSetProperty,
    Component, GLOBAL_SCOPE, MusicDeviceMIDIEvent, OsStatus, StereoBuffers, Test, Unit,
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
        set(&unit, STREAM_FORMAT, scope, &format);
    }
    let callback = RenderCallback {
        call: feed,
        context: std::ptr::null_mut(),
    };
    set(&unit, SET_RENDER_CALLBACK, INPUT_SCOPE, &callback);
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

const TESTS: &[Test] = &[
    (
        "a_stereo_stream_is_processed_channel_by_channel_though_mono_alone_is_reported",
        a_stereo_stream_is_processed_channel_by_channel_though_mono_alone_is_reported,
    ),
    (
        "an_effect_s_unit_of_a_plugin_that_takes_midi_takes_none",
        an_effect_s_unit_of_a_plugin_that_takes_midi_takes_none,
    ),
];

pub fn run() -> ExitCode {
    audiotoolbox::run(&BUNDLE, env!("CARGO_PKG_NAME"), TESTS, || {})
}
