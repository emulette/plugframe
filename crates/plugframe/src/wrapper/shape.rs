//! What a plugin is to a format, as its declarations make it: its buses and event ports, and the kind of plugin a host
//! lists it as.

use crate::layout::{self, Buses};
use crate::parameter::numeric_id_of;
use crate::plugin::Plugin;

/// The pairs of main input and output layouts `P` takes, in its order: its `BUSES`, or where it lists none, each of its
/// `LAYOUTS` the same in and out.
pub fn buses<P: Plugin>() -> Vec<Buses> {
    listed::<P>().collect()
}

/// The names of `P`'s MIDI outputs, one each, in their order: its `MIDI_OUTPUTS`, or where it lists none, plugframe's
/// name of the only one; none for a plugin that sends no notes and MIDI.
pub const fn midi_outputs<P: Plugin>() -> &'static [&'static str] {
    if P::MIDI_OUTPUT && P::MIDI_OUTPUTS.is_empty() {
        &["MIDI Out"]
    } else {
        P::MIDI_OUTPUTS
    }
}

/// The id a format takes for what the plugin names `name` rather than numbers: the hash a parameter's numeric id is of
/// its id, below 2^31.
pub fn numeric_id(name: &str) -> u32 {
    numeric_id_of(name)
}

/// `buses`, without allocating.
pub(crate) fn listed<P: Plugin>() -> impl Iterator<Item = Buses> {
    let layouts = P::LAYOUTS
        .iter()
        .copied()
        .filter(|_| P::BUSES.is_empty())
        .map(Buses::effect);
    P::BUSES.iter().copied().chain(layouts)
}

/// The pair a host that does not choose one gets: the plugin's `DEFAULT_BUSES`, or else the first whose output is
/// stereo, or else the first.
pub(crate) fn default_buses<P: Plugin>() -> Buses {
    if let Some(buses) = P::DEFAULT_BUSES {
        buses
    } else if P::BUSES.is_empty() {
        Buses::effect(layout::default_of(P::LAYOUTS))
    } else {
        layout::default_buses(P::BUSES)
    }
}

/// The buses and event ports a plugin has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// A main audio input.
    pub input: bool,
    /// An audio output.
    pub output: bool,
    /// An event input: the plugin takes notes and MIDI.
    pub midi_input: bool,
    /// An event output: the plugin sends notes and MIDI.
    pub midi_output: bool,
}

impl Shape {
    /// `P`'s shape, from its pairs of buses, which all agree on having an input and an output, and its MIDI.
    pub fn of<P: Plugin>() -> Shape {
        let first = listed::<P>().next();
        Shape {
            input: first.and_then(Buses::input).is_some(),
            output: first.and_then(Buses::output).is_some(),
            midi_input: P::MIDI_INPUT,
            midi_output: P::MIDI_OUTPUT,
        }
    }

    /// The kind of plugin of this shape: without audio a MIDI effect, without an input an instrument, and with an
    /// input an effect, MIDI-controlled where it takes MIDI.
    pub fn kind(self) -> Kind {
        match (self.input, self.output, self.midi_input) {
            (false, false, _) => Kind::MidiEffect,
            (false, true, _) => Kind::Instrument,
            (true, _, true) => Kind::MidiControlledEffect,
            (true, _, false) => Kind::Effect,
        }
    }
}

/// The kind of plugin a host lists a plugin as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An audio effect.
    Effect,
    /// An audio effect that takes notes and MIDI.
    MidiControlledEffect,
    /// An instrument: audio out, without an audio input.
    Instrument,
    /// Notes and MIDI in and out, without audio.
    MidiEffect,
}

impl Kind {
    /// The kind's name, as a plugin's manifest gives it (`[package.metadata.plugframe] kind`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Effect => "effect",
            Self::MidiControlledEffect => "midi-controlled-effect",
            Self::Instrument => "instrument",
            Self::MidiEffect => "midi-effect",
        }
    }
}
