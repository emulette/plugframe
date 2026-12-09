//! plugframe's wide probe: an effect that takes notes, mono or stereo in and stereo out, with 487 parameters, to check
//! plugframe's MIDI-controlled effects and many parameters in hosts and in its bundle tests, and to measure what many
//! parameters cost, not to learn from. A mono input plays on both channels of the output, and a stereo one on its own.
//! Its Gate set to Notes lets the audio through only while a note is held, from the frame of the note's start to the
//! frame of its end; Off, the audio passes as it came. Its Output sets the level, from the frame it changes at. Its 24
//! bands of 20 parameters each, an equalizer's with dynamics, as many as a full EQ, change nothing of the sound.

// plugframe checks the parameters as the plugin builds, every pair of their ids, which past about 300 parameters takes
// the compiler longer than the lint allows.
#![allow(long_running_const_eval)]

use plugframe::{
    Block, Buses, Layout, Message, Param, Parameter, Parameters, Plugin, PluginError, Processor,
    Range, Setup,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_vst3::Vst3Plugin;

/// The parameters that are not a band's, first.
const GLOBALS: [Parameter; 7] = [
    Parameter::new("gate", "Gate", Range::Choice(&["Off", "Notes"]), 0.0),
    Parameter::new(
        "output",
        "Output",
        Range::Linear {
            min: -24.0,
            max: 24.0,
        },
        0.0,
    )
    .with_unit("dB"),
    Parameter::new(
        "mix",
        "Mix",
        Range::Linear {
            min: 0.0,
            max: 100.0,
        },
        100.0,
    )
    .with_unit("%"),
    Parameter::new(
        "width",
        "Width",
        Range::Linear {
            min: 0.0,
            max: 200.0,
        },
        100.0,
    )
    .with_unit("%"),
    Parameter::new("analyzer", "Analyzer", Range::Toggle, 1.0),
    Parameter::new("auto_gain", "Auto Gain", Range::Toggle, 0.0),
    Parameter::new(
        "phase",
        "Phase",
        Range::Choice(&["Zero Latency", "Natural"]),
        0.0,
    ),
];

include!(concat!(env!("OUT_DIR"), "/parameters.rs"));

/// Gate's choice: Off, or `GATE_NOTES`, the audio through only while a note is held.
pub const GATE: Param<usize> = Param::new(PARAMETERS, 0);
pub const GATE_NOTES: usize = 1;
/// The level in dB, applied from the frame it changes at.
pub const OUTPUT: Param<f64> = Param::new(PARAMETERS, 1);
/// The index of the first band's first parameter; band `b`'s parameter `p` is at `FIRST_BAND + b * BAND_PARAMETERS + p`.
pub const FIRST_BAND: usize = GLOBALS.len();
/// The host's bypass, which plugframe adds after the plugin's parameters.
pub const BYPASS: Param<bool> = Param::bypass(PARAMETERS);

pub struct ProbeWide;

impl Plugin for ProbeWide {
    const NAME: &'static str = "plugframe Probe Wide";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = PARAMETERS;
    const BUSES: &'static [Buses] = &[
        Buses::new(Layout::Mono, Layout::Stereo),
        Buses::effect(Layout::Stereo),
    ];
    const MIDI_INPUT: bool = true;

    type Processor = WideProcessor;

    fn new() -> Self {
        ProbeWide
    }

    fn processor(
        &self,
        _setup: &Setup,
        _parameters: &Parameters,
    ) -> Result<WideProcessor, PluginError> {
        Ok(WideProcessor {
            held: [0; 16],
            notes: 0,
        })
    }
}

impl Vst3Plugin for ProbeWide {
    const CLASS_ID: [u32; 4] = [0x5046_5052, 0x4F42_0004, 0x7C0E_D35A, 0x41B9_2F86];
    const SUBCATEGORIES: &'static str = "Fx|Dynamics";
}

impl ClapPlugin for ProbeWide {
    const ID: &'static str = "dev.plugframe.probe.wide";
    const DESCRIPTION: &'static str =
        "Mono or stereo in, stereo out, gated by notes, with 487 parameters";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::EQUALIZER];
}

/// The gate, opened by the notes held. It allocates nothing as it processes.
pub struct WideProcessor {
    /// The keys held on each channel, a bit each.
    held: [u128; 16],
    /// How many keys are held.
    notes: u32,
}

impl WideProcessor {
    fn take(&mut self, message: Message<'_>) {
        let (note, on) = match message {
            Message::NoteOn(note) => (note, true),
            Message::NoteOff(note) => (note, false),
            _ => return,
        };
        let held = &mut self.held[usize::from(note.channel & 0x0F)];
        let bit = 1u128 << (note.key & 0x7F);
        if on != (*held & bit != 0) {
            *held ^= bit;
            self.notes = if on { self.notes + 1 } else { self.notes - 1 };
        }
    }
}

impl Processor for WideProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let gain = 10f32.powf(block.value(OUTPUT) as f32 / 20.0);
        let gated = block.value(GATE) == GATE_NOTES;
        let input = block.input();
        let events = block.events();
        let mut events = events.iter().peekable();
        let frames = block.frames();
        let channels = block.channels();
        for frame in 0..frames {
            while let Some(event) = events.next_if(|event| event.offset <= frame) {
                self.take(event.message);
            }
            let open = if !gated || self.notes > 0 { gain } else { 0.0 };
            for (index, channel) in channels.iter_mut().enumerate() {
                // A mono input plays on every channel; channels the same as the input's hold it already.
                let sample = match input.get(index).or_else(|| input.first()) {
                    Some(input) => input[frame],
                    None => channel[frame],
                };
                channel[frame] = sample * open;
            }
        }
        for event in events {
            self.take(event.message);
        }
    }

    /// Lets go of every note.
    fn reset(&mut self) {
        self.held = [0; 16];
        self.notes = 0;
    }
}

plugframe_vst3::export!(ProbeWide);
plugframe_clap::export!(ProbeWide);
plugframe_glue::export!(ProbeWide);
