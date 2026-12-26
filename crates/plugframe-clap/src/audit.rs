//! The adapter's process calls allocate nothing: its parameter changes, the editor's edits it sends, the host's
//! transport, notes and MIDI, the key, an input of another layout than the output's, blocks of every length up to the
//! most and past it, and the bypass switching, for an effect, an instrument and a MIDI effect. The plugins' processor
//! allocates nothing itself, so that what is counted is the adapter's and plugframe's.

use std::ffi::CStr;

use clack_plugin::events::event_types::{
    MidiEvent, MidiSysExEvent, NoteOffEvent, NoteOnEvent, ParamValueEvent, TransportEvent,
    TransportFlags,
};
use clack_plugin::events::io::EventBuffer;
use clack_plugin::events::{EventFlags, EventHeader, Pckn};
use clack_plugin::plugin::PluginAudioProcessor;
use clack_plugin::process::{Audio, Events, Process};
use clack_plugin::utils::ClapId;
use clap_sys::audio_buffer::clap_audio_buffer;
use plugframe::{
    BYPASS, Block, Buses, Layout, Parameter, Parameters, Plugin, PluginError, Processor, Setup,
    audit,
};

use crate::ClapPlugin;
use crate::edits::Edit;
use crate::processor::AudioProcessor;
use crate::testing::{GAIN, with_processor};

/// The most frames a block has, as `with_processor` sets processing up.
const MAX_FRAMES: usize = 64;
/// Each port's channels: the most a port of the test plugins has.
const CHANNELS: usize = 2;

/// Scales its channels by the gain, the key added in, and sends each of the host's events back through each of its MIDI
/// outputs, at most two.
struct Quiet;

impl Processor for Quiet {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let gain = block.plain(0usize) as f32;
        let key = block
            .key()
            .and_then(|key| key.first().copied())
            .unwrap_or(&[]);
        let input = block.input().first().copied().unwrap_or(&[]);
        let frames = block.frames();
        for channel in block.channels().iter_mut() {
            for frame in 0..frames {
                let given = input.get(frame).copied().unwrap_or(channel[frame]);
                channel[frame] = given * gain + key.get(frame).copied().unwrap_or(0.0);
            }
        }
        for event in block.events() {
            block.send(event);
            block.send(event.with_output(1));
        }
    }

    fn reset(&mut self) {}
}

/// Declares a plugin `$name` of `Quiet`, with the items `$items`.
macro_rules! quiet {
    ($name:ident, $($items:item)*) => {
        struct $name;

        impl Plugin for $name {
            const NAME: &'static str = stringify!($name);
            const VENDOR: &'static str = "plugframe";
            const VERSION: &'static str = "0";
            const PARAMETERS: &'static [Parameter] = &GAIN;
            $($items)*
            type Processor = Quiet;

            fn new() -> Self {
                $name
            }

            fn processor(&self, _setup: &Setup, _parameters: &Parameters) -> Result<Quiet, PluginError> {
                Ok(Quiet)
            }
        }

        impl ClapPlugin for $name {
            const ID: &'static str = concat!("dev.plugframe.audit.", stringify!($name));
            const DESCRIPTION: &'static str = "";
            const FEATURES: &'static [&'static CStr] = &[];
        }
    };
}

quiet! {
    KeyedEffect,
    const MIDI_INPUT: bool = true;
    const MIDI_OUTPUT: bool = true;
    const SIDECHAIN: bool = true;
}
quiet! {
    Widening,
    const BUSES: &'static [Buses] = &[Buses::new(Layout::Mono, Layout::Stereo)];
    const SIDECHAIN: bool = true;
}
quiet! {
    Instrument,
    const BUSES: &'static [Buses] = &[Buses::instrument(Layout::Stereo)];
    const MIDI_INPUT: bool = true;
    const SIDECHAIN: bool = true;
}
quiet! {
    MidiEffect,
    const BUSES: &'static [Buses] = &[Buses::NONE];
    const MIDI_INPUT: bool = true;
    const MIDI_OUTPUT: bool = true;
}

quiet! {
    Splitter,
    const BUSES: &'static [Buses] = &[Buses::NONE];
    const MIDI_INPUT: bool = true;
    const MIDI_OUTPUT: bool = true;
    const MIDI_OUTPUTS: &'static [&'static str] = &["Kick", "Snare"];
}

/// The host's transport, playing at 120 beats a minute in 4/4.
fn transport() -> TransportEvent {
    TransportEvent {
        header: EventHeader::new_core(0, EventFlags::empty()),
        flags: TransportFlags::IS_PLAYING
            | TransportFlags::HAS_TEMPO
            | TransportFlags::HAS_BEATS_TIMELINE
            | TransportFlags::HAS_SECONDS_TIMELINE
            | TransportFlags::HAS_TIME_SIGNATURE,
        song_pos_beats: Default::default(),
        song_pos_seconds: Default::default(),
        tempo: 120.0,
        tempo_inc: 0.0,
        loop_start_beats: Default::default(),
        loop_end_beats: Default::default(),
        loop_start_seconds: Default::default(),
        loop_end_seconds: Default::default(),
        bar_start: Default::default(),
        bar_number: 0,
        time_signature_numerator: 4,
        time_signature_denominator: 4,
    }
}

/// The host's events for a block of `frames` frames, the bypass `bypassed` from its middle: the gain moving, a note
/// played and ended, a controller and system exclusive data.
fn events(frames: u32, bypassed: bool, sysex: &[u8]) -> EventBuffer {
    let gain = ClapId::new(GAIN[0].numeric_id());
    let bypass = ClapId::new(BYPASS.numeric_id());
    let middle = frames / 2;
    let mut events = EventBuffer::with_capacity(16);
    events.push(&ParamValueEvent::new(0, gain, Pckn::match_all(), 0.5));
    events.push(&NoteOnEvent::new(0, Pckn::new(0u8, 0u8, 60u8, 1u32), 1.0));
    events.push(&MidiEvent::new(middle, 0, [0xB0, 1, 64]));
    events.push(&ParamValueEvent::new(
        middle,
        bypass,
        Pckn::match_all(),
        f64::from(u8::from(bypassed)),
    ));
    events.push(&ParamValueEvent::new(
        frames.saturating_sub(1),
        gain,
        Pckn::match_all(),
        0.25,
    ));
    // SAFETY: the bytes outlast the process call.
    events.push(&unsafe { MidiSysExEvent::new(frames.saturating_sub(1), 0, sysex) });
    events.push(&NoteOffEvent::new(
        frames.saturating_sub(1),
        Pckn::new(0u8, 0u8, 60u8, 1u32),
        0.0,
    ));
    events
}

/// The ports a call gives whose channels start at `pointers`.
fn ports(pointers: &mut [[*mut f32; CHANNELS]]) -> Vec<clap_audio_buffer> {
    pointers
        .iter_mut()
        .map(|channels| clap_audio_buffer {
            data32: channels.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: CHANNELS as u32,
            latency: 0,
            constant_mask: 0,
        })
        .collect()
}

/// Runs `P`'s process calls, `inputs` input ports and `outputs` output ports of stereo each, and counts what they
/// allocate. The editor's edits wait to be sent before each call; each block's sysex and the host's lists are made
/// before it.
fn calls_of<P: ClapPlugin>(inputs: usize, outputs: usize) -> u64 {
    let sysex = [0xF0, 0x7D, 0x01, 0xF7];
    let transport = transport();
    with_processor::<P, _>(|processor: &mut AudioProcessor<'_, P>, main_thread| {
        let frames_most = MAX_FRAMES * 3;
        let mut input_samples = vec![[vec![0.25f32; frames_most], vec![0.25; frames_most]]; inputs];
        let mut output_samples = vec![[vec![0.5f32; frames_most], vec![0.5; frames_most]]; outputs];
        let mut calls = 0;
        for frames in [1, 7, MAX_FRAMES, MAX_FRAMES * 3] {
            for bypassed in [false, true, false] {
                let mut input_pointers: Vec<[*mut f32; CHANNELS]> = input_samples
                    .iter_mut()
                    .map(|[left, right]| [left.as_mut_ptr(), right.as_mut_ptr()])
                    .collect();
                let mut output_pointers: Vec<[*mut f32; CHANNELS]> = output_samples
                    .iter_mut()
                    .map(|[left, right]| [left.as_mut_ptr(), right.as_mut_ptr()])
                    .collect();
                let input_ports = ports(&mut input_pointers);
                let mut output_ports = ports(&mut output_pointers);
                let given = events(frames as u32, bypassed, &sysex);
                let mut sent = EventBuffer::with_capacity(1024);
                assert!(
                    main_thread
                        .shared
                        .edits
                        .push(Edit::Begin(GAIN[0].numeric_id()))
                );
                assert!(
                    main_thread
                        .shared
                        .edits
                        .push(Edit::Value(GAIN[0].numeric_id(), 0.75))
                );
                assert!(
                    main_thread
                        .shared
                        .edits
                        .push(Edit::End(GAIN[0].numeric_id()))
                );
                // SAFETY: the ports point at channels of `frames` samples or more, which outlast the call.
                let audio = unsafe {
                    Audio::from_raw_buffers(&input_ports, &mut output_ports, frames as u32)
                };
                let input = given.as_input();
                let mut output = sent.as_output();
                calls += audit::allocator_calls(|| {
                    let status = processor.process(
                        Process {
                            transport: Some(&transport),
                            steady_time: None,
                        },
                        audio,
                        Events {
                            input: &input,
                            output: &mut output,
                        },
                    );
                    assert!(status.is_ok());
                });
                processor.reset();
            }
        }
        calls
    })
}

/// One test, as the count is the whole binary's while a test counts: tests counting at once would count each other's.
#[test]
fn process_calls_allocate_nothing() {
    // The main input and the key; the main output.
    assert_eq!(calls_of::<KeyedEffect>(2, 1), 0, "an effect's");
    assert_eq!(calls_of::<Widening>(2, 1), 0, "a widening effect's");
    // The key alone, and the output.
    assert_eq!(calls_of::<Instrument>(1, 1), 0, "an instrument's");
    assert_eq!(calls_of::<MidiEffect>(0, 0), 0, "a MIDI effect's");
    assert_eq!(calls_of::<Splitter>(0, 0), 0, "one's of two MIDI outputs");
}
