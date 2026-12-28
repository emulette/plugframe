//! plugframe's mono probe: an effect of mono in and out alone, whose AU processes each channel of a stream of more
//! channels with a processor of its own (`Plugin::PROCESSOR_PER_CHANNEL`), to check that in hosts and in its bundle
//! tests, not to learn from. Its Hold plays the highest sample its processor has had since it started over, which shows
//! whose samples the processor had; its Gain sets the level.
//!
//! It takes MIDI: `REMOTE_CONTROLLER`, turned on, sets the Gain to `REMOTE_GAIN` as an edit the host is told of
//! (`ParameterEdits`), as the instrument probe's does. Its AU is an effect that gets no MIDI all the same, and Pro Tools
//! runs it in multi-mono, an instance and a MIDI input for each channel, as its manifest says.
//!
//! On a track named `UNSAVED_TRACK` it panics as it is saved, which shows what the host then gets.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use plugframe::{
    Block, Layout, Message, Param, Parameter, ParameterEdits, Parameters, Plugin, PluginError,
    Processor, Range, Setup, StateKind, Track, units,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_vst3::Vst3Plugin;

const PARAMETERS: &[Parameter] = &[
    Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 24.0,
        },
        0.0,
    )
    .with_unit("dB"),
    Parameter::new("hold", "Hold", Range::Toggle, 0.0),
];

/// The level in dB.
pub const GAIN: Param<f64> = Param::new(PARAMETERS, 0);
/// Whether the output is the highest sample so far rather than the input.
pub const HOLD: Param<bool> = Param::new(PARAMETERS, 1);
/// The controller, MIDI's undefined 85, that, turned on, sets the Gain to `REMOTE_GAIN` as an edit from outside the
/// editor.
pub const REMOTE_CONTROLLER: u8 = 85;
/// The Gain, in dB, the remote controller sets.
pub const REMOTE_GAIN: f64 = -12.0;
/// The name of the track on which the probe cannot be saved.
pub const UNSAVED_TRACK: &str = "plugframe Probe Mono panics as it is saved";

pub struct ProbeMono {
    edits: OnceLock<ParameterEdits>,
    /// Whether the track is the one named `UNSAVED_TRACK`.
    unsaved: AtomicBool,
}

impl Plugin for ProbeMono {
    const NAME: &'static str = "plugframe Probe Mono";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = PARAMETERS;
    const LAYOUTS: &'static [Layout] = &[Layout::Mono];
    const PROCESSOR_PER_CHANNEL: bool = true;
    const MIDI_INPUT: bool = true;

    type Processor = MonoProcessor;

    fn new() -> Self {
        ProbeMono {
            edits: OnceLock::new(),
            unsaved: AtomicBool::new(false),
        }
    }

    fn set_track(&self, track: &Track) {
        let unsaved = track.name.as_deref() == Some(UNSAVED_TRACK);
        self.unsaved.store(unsaved, Ordering::Relaxed);
    }

    fn save(&self, _kind: StateKind) -> Vec<u8> {
        assert!(
            !self.unsaved.load(Ordering::Relaxed),
            "the probe panics as it is saved on this track"
        );
        Vec::new()
    }

    fn set_parameter_edits(&self, edits: ParameterEdits) {
        let _ = self.edits.set(edits);
    }

    fn processor(
        &self,
        _setup: &Setup,
        _parameters: &Parameters,
    ) -> Result<MonoProcessor, PluginError> {
        Ok(MonoProcessor {
            highest: 0.0,
            edits: self.edits.get().cloned().unwrap_or_default(),
            remote: false,
        })
    }
}

impl Vst3Plugin for ProbeMono {
    const CLASS_ID: [u32; 4] = [0x5046_5052, 0x4F42_0005, 0x3E95_A8D1, 0x72FC_1B64];
    const SUBCATEGORIES: &'static str = "Fx|Tools";
}

impl ClapPlugin for ProbeMono {
    const ID: &'static str = "dev.plugframe.probe.mono";
    const DESCRIPTION: &'static str = "Mono in and out, a gain and a peak hold";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
}

/// The gain and the hold of one channel.
pub struct MonoProcessor {
    /// The highest sample since the start, and not below 0.
    highest: f32,
    edits: ParameterEdits,
    /// Whether the remote controller is on, as the processor last saw it.
    remote: bool,
}

impl Processor for MonoProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        for event in block.events().iter() {
            if let Message::ControlChange {
                controller: REMOTE_CONTROLLER,
                value,
                ..
            } = event.message
            {
                let on = value >= 0.5;
                if on && !self.remote {
                    self.edits.begin(GAIN);
                    self.edits.set_value(GAIN, REMOTE_GAIN);
                    self.edits.end(GAIN);
                }
                self.remote = on;
            }
        }
        let gain = units::db_to_gain(block.value(GAIN)) as f32;
        let hold = block.value(HOLD);
        for channel in block.channels() {
            for sample in channel.iter_mut() {
                self.highest = self.highest.max(*sample);
                *sample = gain * if hold { self.highest } else { *sample };
            }
        }
    }

    fn reset(&mut self) {
        self.highest = 0.0;
    }
}

plugframe_vst3::export!(ProbeMono);
plugframe_clap::export!(ProbeMono);
plugframe_glue::export!(ProbeMono);
