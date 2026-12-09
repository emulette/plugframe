//! Chords: a MIDI effect, with no audio, that plays a chord for each note the host plays, the note its root, and passes
//! every other event on as it came. A chord ends as its root does, whatever chord the user chose meanwhile. Its editor
//! has a menu of the chords and a check box for the host's bypass, which passes the host's notes on alone.

use plugframe::{
    Block, Buses, Editor, Event, Message, Note, Param, Parameter, Parameters, Plugin, PluginError,
    Processor, Range, Setup,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_ui::egui::{self, Ui, vec2};
use plugframe_ui::{Frame, widgets};
use plugframe_vst3::Vst3Plugin;

/// The chords, as the semitones each note is above the root, in the order the chord parameter lists them.
pub const CHORDS: [&[u8]; 5] = [
    &[0, 4, 7],
    &[0, 3, 7],
    &[0, 7, 12],
    &[0, 4, 7, 11],
    &[0, 3, 7, 10],
];

/// The parameters, in the order hosts list them.
const PARAMETERS: [Parameter; 1] = [Parameter::new(
    "chord",
    "Chord",
    Range::Choice(&["Major", "Minor", "Power", "Major 7th", "Minor 7th"]),
    0.0,
)];

/// The chord each note plays, an index of `CHORDS`.
pub const CHORD: Param<usize> = Param::new(&PARAMETERS, 0);
/// The host's bypass, which plugframe adds after the plugin's parameters: bypassed, the host's events pass on as they
/// came.
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);

/// The MIDI channels and keys.
const CHANNELS: usize = 16;
const KEYS: usize = 128;

pub struct Chords;

impl Plugin for Chords {
    const NAME: &'static str = "plugframe Chords";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    // No audio, notes and MIDI in and out: a MIDI effect.
    const BUSES: &'static [Buses] = &[Buses::NONE];
    const MIDI_INPUT: bool = true;
    const MIDI_OUTPUT: bool = true;

    type Processor = ChordsProcessor;

    fn new() -> Self {
        Chords
    }

    fn processor(
        &self,
        _setup: &Setup,
        _parameters: &Parameters,
    ) -> Result<ChordsProcessor, PluginError> {
        Ok(ChordsProcessor {
            playing: [[None; KEYS]; CHANNELS],
        })
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(plugframe_ui::editor(
            vec2(280.0, 100.0),
            (),
            update,
        )))
    }
}

/// The editor's layout, drawn each frame: the widgets bound to a parameter reach the host as edits.
fn update(ui: &mut Ui, _state: &mut (), frame: &mut Frame<'_, ()>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Chords");
        widgets::choice(ui, frame, CHORD);
        widgets::toggle(ui, frame, BYPASS);
    });
}

/// The chord each held note plays. It allocates nothing as it processes.
pub struct ChordsProcessor {
    /// The chord each key of each channel started, an index of `CHORDS`; `None` for a key that plays none.
    playing: [[Option<usize>; KEYS]; CHANNELS],
}

impl ChordsProcessor {
    /// Where the chord of `key` on `channel` is kept; `None` out of MIDI's range.
    fn chord_of(&mut self, channel: u8, key: u8) -> Option<&mut Option<usize>> {
        self.playing
            .get_mut(usize::from(channel))?
            .get_mut(usize::from(key))
    }
}

/// The keys of `chord` on `root`, those MIDI has.
fn keys(chord: usize, root: u8) -> impl Iterator<Item = u8> {
    CHORDS[chord]
        .iter()
        .filter_map(move |interval| root.checked_add(*interval).filter(|key| *key < KEYS as u8))
}

/// `note` at `key`: the root keeps the host's id, which names it alone; the notes the chord adds have none.
fn at(note: Note, key: u8) -> Note {
    let mut added = note;
    if key != note.key {
        added.id = None;
    }
    added.key = key;
    added
}

impl Processor for ChordsProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let chosen = block.value(CHORD).min(CHORDS.len() - 1);
        for event in block.events() {
            let offset = event.offset;
            match event.message {
                Message::NoteOn(note) => {
                    if let Some(chord) = self.chord_of(note.channel, note.key) {
                        *chord = Some(chosen);
                    }
                    for key in keys(chosen, note.key) {
                        block.send(Event::new(offset, Message::NoteOn(at(note, key))));
                    }
                }
                Message::NoteOff(note) => {
                    // The chord its note on started, or the root alone for a note on the processor did not see.
                    let chord = self.chord_of(note.channel, note.key).and_then(Option::take);
                    match chord {
                        Some(chord) => {
                            for key in keys(chord, note.key) {
                                block.send(Event::new(offset, Message::NoteOff(at(note, key))));
                            }
                        }
                        None => {
                            block.send(event);
                        }
                    }
                }
                // An expression of every note of a key changes each of its chord's.
                Message::Expression(change) if change.id.is_none() => {
                    let chord = self
                        .chord_of(change.channel, change.key)
                        .and_then(|chord| *chord);
                    match chord {
                        Some(chord) => {
                            for key in keys(chord, change.key) {
                                let mut changed = change;
                                changed.key = key;
                                block.send(Event::new(offset, Message::Expression(changed)));
                            }
                        }
                        None => {
                            block.send(event);
                        }
                    }
                }
                _ => {
                    block.send(event);
                }
            }
        }
    }

    /// Forgets the chords held: after a reset, plugframe ends the notes the processor left playing.
    fn reset(&mut self) {
        self.playing = [[None; KEYS]; CHANNELS];
    }
}

impl Vst3Plugin for Chords {
    const CLASS_ID: [u32; 4] = [0x5046_4348, 0x4F52_0001, 0x93D1_6A0E, 0x2C47_B85F];
    // VST3 names no category of MIDI effects; its buses, events alone, make it one.
    const SUBCATEGORIES: &'static str = "Fx|Tools";
}

impl ClapPlugin for Chords {
    const ID: &'static str = "dev.plugframe.example.chords";
    const DESCRIPTION: &'static str = "Plays a chord for each note";
    // plugframe lists `note-effect`, the feature of a MIDI effect, itself.
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
}

plugframe_vst3::export!(Chords);
plugframe_clap::export!(Chords);
plugframe_glue::export!(Chords);
