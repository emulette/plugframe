//! The chords through each format: plughost gives the plugin notes and MIDI as a host's track does, block by block, and
//! reads what it sends, alone and into the example synth.

use plugframe::Plugin;
use plugframe_example_chords::{CHORD, Chords};
use plugframe_test_host::plughost::{
    BlockContext, ChainSlot, Event, EventData, Events, Layout, Note, Transport,
};
use plugframe_test_host::{BLOCK, Bundle, Format, Plugin as Hosted, SAMPLE_RATE, errors};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Chords",
    clap_id: "dev.plugframe.example.chords",
    au_unit: "aumi:PfCh:Pfrm",
};

/// The example synth, which the chords play.
const SYNTH: Bundle = Bundle {
    name: "plugframe Synth",
    clap_id: "dev.plugframe.example.synth",
    au_unit: "aumu:PfSy:Pfrm",
};

/// The middle C.
const C4: u8 = 60;
/// The minor chord's index.
const MINOR: usize = 1;

/// The chords in a chain of their own, without audio, as a host's MIDI track has them.
fn chords(format: Format) -> Hosted {
    Hosted::with_layout(&BUNDLE, format, Layout::None)
}

/// Sets the chord to the one at `index`: plughost's value is a VST3 parameter's normalized value, and a CLAP
/// parameter's plain value's place between its least and its most, which for a choice are the same.
fn choose(plugin: &mut Hosted, index: usize) {
    let parameter = &Chords::PARAMETERS[CHORD.index()];
    plugin.set(parameter.numeric_id(), parameter.normalized(index as f64));
}

/// Processes a block of `frames` frames without audio, with `events`; what the plugin sent, each event's offset and
/// data, its system exclusive bytes copied out.
fn process(plugin: &mut Hosted, frames: usize, events: &[Event<'_>]) -> Vec<(usize, Sent)> {
    let block: Events = events.iter().copied().collect();
    let mut produced = Events::for_block();
    plugin
        .chain
        .process_audio_f32(
            &BlockContext::new(frames).with_transport(Transport::new(0, true)),
            &[],
            &mut [],
            &[],
            &block,
            &mut produced,
        )
        .expect(errors::PLUGIN_PROCESSES);
    produced
        .iter()
        .map(|event| (event.offset, Sent::of(event.data)))
        .collect()
}

/// An event the plugin sent, as a test compares it.
#[derive(Debug, PartialEq)]
enum Sent {
    NoteOn(u8),
    NoteOff(u8),
    Midi([u8; 3]),
    SysEx(Vec<u8>),
    Other,
}

impl Sent {
    fn of(data: EventData<'_>) -> Sent {
        match data {
            EventData::NoteOn(note) => Sent::NoteOn(note.key),
            EventData::NoteOff(note) => Sent::NoteOff(note.key),
            EventData::Midi([status, first, second]) => match status & 0xF0 {
                0x90 if second > 0 => Sent::NoteOn(first),
                0x80 | 0x90 => Sent::NoteOff(first),
                _ => Sent::Midi([status, first, second]),
            },
            EventData::SysEx(bytes) => Sent::SysEx(bytes.to_vec()),
            _ => Sent::Other,
        }
    }
}

fn note_on(offset: usize, key: u8) -> Event<'static> {
    Event::new(offset, EventData::NoteOn(Note::new(0, key, 1.0)))
}

fn note_off(offset: usize, key: u8) -> Event<'static> {
    Event::new(offset, EventData::NoteOff(Note::new(0, key, 0.0)))
}

pub fn a_note_plays_its_chord_at_its_frame(format: Format) {
    let mut plugin = chords(format);
    let sent = process(&mut plugin, BLOCK, &[note_on(100, C4)]);
    assert_eq!(
        sent,
        [
            (100, Sent::NoteOn(C4)),
            (100, Sent::NoteOn(C4 + 4)),
            (100, Sent::NoteOn(C4 + 7)),
        ]
    );
}

pub fn a_chord_ends_as_it_started_whatever_the_chord_chosen_since(format: Format) {
    let mut plugin = chords(format);
    choose(&mut plugin, MINOR);
    process(&mut plugin, BLOCK, &[note_on(0, C4)]);
    choose(&mut plugin, 0);
    let sent = process(&mut plugin, BLOCK, &[note_off(200, C4)]);
    assert_eq!(
        sent,
        [
            (200, Sent::NoteOff(C4)),
            (200, Sent::NoteOff(C4 + 3)),
            (200, Sent::NoteOff(C4 + 7)),
        ]
    );
}

pub fn other_events_pass_on_as_they_came(format: Format) {
    let mut plugin = chords(format);
    let modulation = [0xB0, 1, 64];
    let sysex = [0xF0, 0x7D, 0x01, 0xF7];
    let sent = process(
        &mut plugin,
        BLOCK,
        &[Event::midi(0, modulation), Event::sysex(20, &sysex)],
    );
    assert_eq!(
        sent,
        [
            (0, Sent::Midi(modulation)),
            (20, Sent::SysEx(sysex.to_vec()))
        ]
    );
}

/// The chords before the example synth, in one chain as a host's instrument track has a MIDI effect before its
/// instrument: the synth plays the chord, and plughost reads what the chords sent it.
pub fn the_chords_play_the_synth(format: Format) {
    let mut plugin = chords(format);
    let synth = Hosted::with_layout(&SYNTH, format, Layout::None);
    let reference = synth.chain.references()[0].clone();
    plugin
        .chain
        .insert_slot(1, &ChainSlot::new(reference))
        .expect(errors::PLUGIN_LOADS);
    let config = plugin
        .chain
        .main_bus_config(
            SAMPLE_RATE,
            BLOCK,
            Layout::None,
            &[Layout::None, Layout::Stereo],
        )
        .expect(errors::PLUGIN_LOADS)
        .with_event_output_slots(vec![0]);
    plugin
        .chain
        .prepare_audio(&config)
        .expect(errors::PLUGIN_LOADS);
    let block: Events = [note_on(100, C4)].into_iter().collect();
    let (mut left, mut right) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let mut produced = Events::for_block();
    plugin
        .chain
        .process_audio_f32(
            &BlockContext::new(BLOCK).with_transport(Transport::new(0, true)),
            &[],
            &mut [&mut left, &mut right],
            &[],
            &block,
            &mut produced,
        )
        .expect(errors::PLUGIN_PROCESSES);
    let sent: Vec<(usize, Sent)> = plugin.chain.slot_events()[0]
        .iter()
        .map(|event| (event.offset, Sent::of(event.data)))
        .collect();
    assert_eq!(
        sent,
        [
            (100, Sent::NoteOn(C4)),
            (100, Sent::NoteOn(C4 + 4)),
            (100, Sent::NoteOn(C4 + 7)),
        ]
    );
    assert!(left[..100].iter().all(|&sample| sample == 0.0));
    assert!(left[100..].iter().any(|&sample| sample != 0.0));
}
