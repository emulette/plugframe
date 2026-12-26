//! A polyphonic synthesizer: an instrument, with no audio input, that plays the host's notes on up to 16 voices, each
//! an oscillator through an attack and a release. A note's velocity sets its level, a channel's pitch bend tunes its
//! notes and its sustain pedal holds them, and a host that gives notes expressions of their own changes each note's
//! gain, pan and tuning. Its editor has a control for each parameter and the host's bypass, which silences it.

mod voices;

use plugframe::{
    Block, Buses, Editor, Layout, Message, Param, Parameter, Parameters, Plugin, PluginError,
    Processor, Range, Setup, Smoothed, Tail, units,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_ui::egui::{self, Ui, vec2};
use plugframe_ui::{Frame, widgets};
use plugframe_vst3::Vst3Plugin;

use voices::{Settings, Voices, Waveform};

/// The parameters, in the order hosts list them.
const PARAMETERS: [Parameter; 5] = [
    Parameter::new(
        "waveform",
        "Waveform",
        Range::Choice(&["Sine", "Triangle", "Saw"]),
        2.0,
    ),
    Parameter::new(
        "attack",
        "Attack",
        Range::Logarithmic {
            min: 1.0,
            max: 2_000.0,
        },
        5.0,
    )
    .with_unit("ms"),
    Parameter::new(
        "release",
        "Release",
        Range::Logarithmic {
            min: 5.0,
            max: 5_000.0,
        },
        300.0,
    )
    .with_unit("ms"),
    Parameter::new(
        "bend-range",
        "Bend Range",
        Range::Steps { min: 0, max: 24 },
        2.0,
    )
    .with_unit("st"),
    Parameter::new(
        "volume",
        "Volume",
        Range::Linear {
            min: -48.0,
            max: 0.0,
        },
        -12.0,
    )
    .with_unit("dB"),
];

/// The oscillator's waveform, a choice of `Waveform`'s.
pub const WAVEFORM: Param<usize> = Param::new(&PARAMETERS, 0);
/// How long a note takes to rise to its level, in ms.
pub const ATTACK: Param<f64> = Param::new(&PARAMETERS, 1);
/// How long a note takes to fall silent once it ends, in ms.
pub const RELEASE: Param<f64> = Param::new(&PARAMETERS, 2);
/// How far a full pitch bend tunes, up or down, in semitones.
pub const BEND_RANGE: Param<i32> = Param::new(&PARAMETERS, 3);
/// The output's level in dB.
pub const VOLUME: Param<f64> = Param::new(&PARAMETERS, 4);
/// The host's bypass, which plugframe adds after the plugin's parameters: bypassed, the synth is silent.
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);

/// How many notes sound at once at most.
pub const VOICES: usize = voices::VOICES;
/// How long the volume takes to move to a new value.
pub const RAMP_SECONDS: f64 = 0.01;
/// The controller of the sustain pedal, down from the middle of its values up.
const SUSTAIN: u8 = 64;
/// The controllers that end a channel's notes, as MIDI's "all sound off" and "all notes off".
const ALL_SOUND_OFF: u8 = 120;
const ALL_NOTES_OFF: u8 = 123;

pub struct Synth;

impl Plugin for Synth {
    const NAME: &'static str = "plugframe Synth";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    // An output without an input: an instrument. The host picks one, stereo where it does not ask.
    const BUSES: &'static [Buses] = &[
        Buses::instrument(Layout::Stereo),
        Buses::instrument(Layout::Mono),
    ];
    const MIDI_INPUT: bool = true;
    const VOICES: u32 = VOICES as u32;

    type Processor = SynthProcessor;

    fn new() -> Self {
        Synth
    }

    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<SynthProcessor, PluginError> {
        Ok(SynthProcessor {
            voices: Voices::new(setup.sample_rate),
            sample_rate: setup.sample_rate,
            volume: Smoothed::new(
                units::db_to_gain(parameters.value(VOLUME)) as f32,
                RAMP_SECONDS,
                setup.sample_rate,
            ),
            bend_range: parameters.value(BEND_RANGE),
        })
    }

    /// A note's release goes on after it ends: so many samples, so that a host that stops processing a silent instrument
    /// lets the release finish.
    fn tail(&self, setup: &Setup, parameters: &Parameters) -> Tail {
        Tail::Samples((parameters.value(RELEASE) / 1_000.0 * setup.sample_rate).ceil() as u32)
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(plugframe_ui::editor(
            vec2(340.0, 220.0),
            (),
            update,
        )))
    }
}

/// The editor's layout, drawn each frame: the widgets bound to a parameter reach the host as edits.
fn update(ui: &mut Ui, _state: &mut (), frame: &mut Frame<'_, ()>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Synth");
        widgets::choice(ui, frame, WAVEFORM);
        widgets::slider(ui, frame, ATTACK);
        widgets::slider(ui, frame, RELEASE);
        widgets::steps(ui, frame, BEND_RANGE);
        widgets::slider(ui, frame, VOLUME);
        widgets::toggle(ui, frame, BYPASS);
    });
}

/// The voices and the output's volume. It allocates nothing as it processes.
pub struct SynthProcessor {
    voices: Voices,
    sample_rate: f64,
    volume: Smoothed,
    /// The bend range the voices are tuned with.
    bend_range: i32,
}

impl SynthProcessor {
    /// What the voices play by in a block of `block`'s values.
    fn settings(&self, block: &Block<'_, '_>) -> Settings {
        let samples = |ms: f64| (ms / 1_000.0 * self.sample_rate).round().max(1.0);
        Settings {
            waveform: Waveform::of(block.value(WAVEFORM)),
            attack: 1.0 / samples(block.value(ATTACK)) as f32,
            release: samples(block.value(RELEASE)) as u32,
            bend_range: block.value(BEND_RANGE) as f32,
        }
    }

    /// Plays what `message` says.
    fn take(&mut self, message: Message<'_>, settings: &Settings) {
        match message {
            Message::NoteOn(note) => self.voices.start(note, settings),
            Message::NoteOff(note) => self.voices.stop(note, settings),
            Message::Expression(change) => self.voices.express(change, settings),
            Message::PitchBend { channel, value } => self.voices.bend(channel, value, settings),
            Message::ControlChange {
                channel,
                controller: SUSTAIN,
                value,
            } => self.voices.sustain(channel, value >= 0.5, settings),
            Message::ControlChange {
                channel,
                controller: ALL_SOUND_OFF,
                ..
            } => self.voices.silence(channel),
            Message::ControlChange {
                channel,
                controller: ALL_NOTES_OFF,
                ..
            } => self.voices.stop_all(channel, settings),
            _ => {}
        }
    }
}

impl Processor for SynthProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let settings = self.settings(block);
        let bend_range = block.value(BEND_RANGE);
        if bend_range != self.bend_range {
            self.bend_range = bend_range;
            self.voices.retune(&settings);
        }
        self.volume
            .set_target(units::db_to_gain(block.value(VOLUME)) as f32);
        // The events in order, each taken at its frame: a note starts on the sample its offset names.
        let events = block.events();
        let mut events = events.iter().peekable();
        let frames = block.frames();
        let channels = block.channels();
        for frame in 0..frames {
            while let Some(event) = events.next_if(|event| event.offset <= frame) {
                self.take(event.message, &settings);
            }
            let volume = self.volume.advance();
            let (left, right) = self.voices.next(&settings);
            match channels {
                [mono] => mono[frame] = (left + right) * 0.5 * volume,
                [left_out, right_out, ..] => {
                    left_out[frame] = left * volume;
                    right_out[frame] = right * volume;
                }
                [] => {}
            }
        }
        // The events past the last frame, as all those of a block of no frames, by which a host may end a note between
        // blocks.
        for event in events {
            self.take(event.message, &settings);
        }
    }

    /// Silences every voice, as the host asks when its next block does not follow on from the last.
    fn reset(&mut self) {
        self.voices.clear();
    }
}

impl Vst3Plugin for Synth {
    const CLASS_ID: [u32; 4] = [0x5046_5359, 0x4E54_0001, 0x5E0A_C2D7, 0x41B9_8F63];
    const SUBCATEGORIES: &'static str = "Instrument|Synth";
}

impl ClapPlugin for Synth {
    const ID: &'static str = "dev.plugframe.example.synth";
    const DESCRIPTION: &'static str = "A polyphonic synthesizer";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::SYNTHESIZER];
}

plugframe_vst3::export!(Synth);
plugframe_clap::export!(Synth);
plugframe_glue::export!(Synth);
