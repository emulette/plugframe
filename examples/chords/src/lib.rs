//! Chords: a MIDI effect, with no audio, that plays a chord for each note the host plays, the note its root, and passes
//! every other event on as it came. A chord ends as its root does, whatever chord the user chose meanwhile, and a key
//! played again while it sounds ends every note its chords started with its last note off. A key of several chords
//! plays until the last of them ends. Its editor has a menu of the chords and a check box for the host's bypass, which
//! passes the host's notes on alone.

use plugframe::{
    Block, Buses, Editor, Event, Message, Note, Param, Parameter, Parameters, Plugin, PluginError,
    Processor, Range, Setup,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_ui::egui::{self, Ui, vec2};
use plugframe_ui::{Frame, widgets};
use plugframe_vst3::Vst3Plugin;

/// The chords, as the semitones each note is above the root, at most 15, in the order the chord parameter lists them.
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
/// The controllers that end every note of their channel, which the instrument after the processor ends with no note
/// off.
const ALL_SOUND_OFF: u8 = 120;
const ALL_NOTES_OFF: u8 = 123;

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
            playing: [[Held::default(); KEYS]; CHANNELS],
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

/// What a key of a channel started: every interval of the chords its note ons played, a bit each, and how many of its
/// note ons have not ended. A key played again before it ends, the chord changed meanwhile, holds the notes of both
/// chords, which its last note off ends.
#[derive(Debug, Clone, Copy, Default)]
struct Held {
    intervals: u16,
    notes: u32,
}

/// The chord each held note plays. It allocates nothing as it processes.
pub struct ChordsProcessor {
    playing: [[Held; KEYS]; CHANNELS],
}

impl ChordsProcessor {
    /// What `key` on `channel` holds; `None` out of MIDI's range.
    fn held(&mut self, channel: u8, key: u8) -> Option<&mut Held> {
        self.playing
            .get_mut(usize::from(channel))?
            .get_mut(usize::from(key))
    }

    /// Whether a chord held on `channel` has `key`, as its root or a note above it.
    fn plays(&self, channel: u8, key: u8) -> bool {
        let Some(playing) = self.playing.get(usize::from(channel)) else {
            return false;
        };
        (0..=key)
            .zip(playing)
            .any(|(root, held)| keys(held.intervals, root).any(|played| played == key))
    }
}

/// The intervals of `chord`, a bit each.
fn intervals(chord: usize) -> u16 {
    CHORDS[chord]
        .iter()
        .fold(0, |intervals, interval| intervals | 1 << interval)
}

/// The keys `intervals` above `root`, those MIDI has, the lowest first.
fn keys(intervals: u16, root: u8) -> impl Iterator<Item = u8> {
    (0..u16::BITS as u8)
        .filter(move |interval| intervals & 1 << interval != 0)
        .filter_map(move |interval| root.checked_add(interval).filter(|key| *key < KEYS as u8))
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
                    let chord = intervals(chosen);
                    if let Some(held) = self.held(note.channel, note.key) {
                        held.intervals |= chord;
                        held.notes = held.notes.saturating_add(1);
                    }
                    for key in keys(chord, note.key) {
                        block.send(Event::new(offset, Message::NoteOn(at(note, key))));
                    }
                }
                Message::NoteOff(note) => {
                    let ended = self.held(note.channel, note.key).and_then(|held| {
                        held.notes = held.notes.checked_sub(1)?;
                        (held.notes == 0).then(|| std::mem::take(held).intervals)
                    });
                    // Not the key's last note off, or one of a note the processor did not see start: the host's own.
                    let Some(intervals) = ended else {
                        block.send(event);
                        continue;
                    };
                    for key in keys(intervals, note.key) {
                        // Without an id it ends every note of its key, so the last chord that has the key sends it.
                        if !self.plays(note.channel, key) {
                            let mut off = note;
                            off.key = key;
                            off.id = None;
                            block.send(Event::new(offset, Message::NoteOff(off)));
                        }
                    }
                }
                // An expression of every note of a key changes each of the notes its chords started.
                Message::Expression(change) if change.id.is_none() => {
                    let held = self
                        .held(change.channel, change.key)
                        .map_or(0, |held| held.intervals);
                    if held == 0 {
                        block.send(event);
                    }
                    for key in keys(held, change.key) {
                        let mut changed = change;
                        changed.key = key;
                        block.send(Event::new(offset, Message::Expression(changed)));
                    }
                }
                // The notes the channel's chords started end with it, so a key played again starts a chord afresh.
                Message::ControlChange {
                    channel,
                    controller: ALL_SOUND_OFF | ALL_NOTES_OFF,
                    ..
                } => {
                    block.send(event);
                    if let Some(playing) = self.playing.get_mut(usize::from(channel)) {
                        *playing = [Held::default(); KEYS];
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
        self.playing = [[Held::default(); KEYS]; CHANNELS];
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
