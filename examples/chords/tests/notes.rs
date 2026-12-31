//! The notes a key plays and ends, the keys MIDI has not, the notes' ids, the notes an expression reaches, a note off the
//! processor did not see the start of, the events that pass on, and the bypass.

use plugframe::testing::TestHost;
use plugframe::{
    Event, Expression, Message, Note, NoteExpression, PluginError, ProcessMode, Transport,
};
use plugframe_example_chords::{BYPASS, CHORD, Chords};

const SAMPLE_RATE: f64 = 48_000.0;
const MAX_FRAMES: usize = 1_024;
const BLOCK: usize = 512;
/// The power chord's index: root, fifth and octave.
const POWER: usize = 2;

fn chords() -> Result<TestHost<Chords>, PluginError> {
    let host = TestHost::<Chords>::new();
    host.activate(SAMPLE_RATE, MAX_FRAMES, ProcessMode::Realtime)?;
    Ok(host)
}

/// Processes a block with `events`; the notes and expressions the plugin sent, any other event as empty system
/// exclusive data, which these tests do not expect.
fn process(host: &TestHost<Chords>, events: &[Event<'_>]) -> Vec<(usize, Message<'static>)> {
    let mut sent = host.process_events(BLOCK, &mut [], None, events, Transport::default());
    sent.events()
        .iter()
        .map(|event| match event.message {
            Message::NoteOn(note) => (event.offset, Message::NoteOn(note)),
            Message::NoteOff(note) => (event.offset, Message::NoteOff(note)),
            Message::Expression(change) => (event.offset, Message::Expression(change)),
            _ => (event.offset, Message::SysEx(&[])),
        })
        .collect()
}

fn on(key: u8) -> Message<'static> {
    Message::NoteOn(Note::new(0, key, 1.0))
}

fn off(key: u8) -> Message<'static> {
    Message::NoteOff(Note::new(0, key, 0.0))
}

#[test]
fn a_chord_plays_the_keys_midi_has_alone() -> Result<(), PluginError> {
    let host = chords()?;
    host.parameters().set_value(CHORD, POWER);
    let sent = process(&host, &[Event::new(3, on(118))]);
    assert_eq!(sent, [(3, on(118)), (3, on(125))], "no octave above 127");
    Ok(())
}

#[test]
fn a_key_played_again_ends_the_notes_of_both_chords_with_its_last_note_off()
-> Result<(), PluginError> {
    let host = chords()?;
    process(&host, &[Event::new(0, on(60))]);
    // Minor, the second chord, adds 63 beside the major's 64 and 67.
    host.parameters().set_value(CHORD, 1);
    process(&host, &[Event::new(0, on(60))]);
    let sent = process(&host, &[Event::new(0, off(60))]);
    assert_eq!(
        sent,
        [(0, off(60))],
        "the first note off ends the root alone"
    );
    let sent = process(&host, &[Event::new(0, off(60))]);
    assert_eq!(
        sent,
        [60, 63, 64, 67].map(|key| (0, off(key))),
        "the last ends every note the key started"
    );
    let sent = process(&host, &[Event::new(0, off(60))]);
    assert_eq!(sent, [(0, off(60))], "and then the key holds nothing");
    Ok(())
}

#[test]
fn a_key_of_two_chords_ends_with_the_last_of_them() -> Result<(), PluginError> {
    // C major's third is E major's root, which the host starts and ends with an id.
    let root = Note::new(0, 64, 1.0).with_id(9);
    let root_off = Message::NoteOff(Note::new(0, 64, 0.0).with_id(9));
    let c_first = [(off(60), vec![60, 67]), (root_off, vec![64, 68, 71])];
    let e_first = [(root_off, vec![68, 71]), (off(60), vec![60, 64, 67])];
    for ends in [c_first, e_first] {
        let host = chords()?;
        process(
            &host,
            &[Event::new(0, on(60)), Event::new(0, Message::NoteOn(root))],
        );
        for (end, ended) in ends {
            let sent = process(&host, &[Event::new(0, end)]);
            let expected: Vec<_> = ended.into_iter().map(|key| (0, off(key))).collect();
            assert_eq!(sent, expected, "after {end:?}");
        }
    }
    Ok(())
}

#[test]
fn the_root_keeps_the_host_s_id_and_the_added_notes_have_none() -> Result<(), PluginError> {
    let host = chords()?;
    let root = Note::new(0, 60, 1.0).with_id(9);
    let sent = process(&host, &[Event::new(0, Message::NoteOn(root))]);
    assert_eq!(sent, [(0, Message::NoteOn(root)), (0, on(64)), (0, on(67))]);
    Ok(())
}

#[test]
fn an_expression_of_a_key_reaches_its_chord_and_one_of_an_id_its_root() -> Result<(), PluginError> {
    let host = chords()?;
    process(
        &host,
        &[Event::new(
            0,
            Message::NoteOn(Note::new(0, 60, 1.0).with_id(9)),
        )],
    );
    let pressure = |key| NoteExpression::new(0, key, Expression::Pressure, 0.5);
    let sent = process(&host, &[Event::new(5, Message::Expression(pressure(60)))]);
    assert_eq!(
        sent,
        [60, 64, 67].map(|key| (5, Message::Expression(pressure(key))))
    );
    let tuned = NoteExpression::new(0, 60, Expression::Tuning, 1.0).with_id(9);
    let sent = process(&host, &[Event::new(5, Message::Expression(tuned))]);
    assert_eq!(sent, [(5, Message::Expression(tuned))]);
    Ok(())
}

#[test]
fn all_notes_off_and_all_sound_off_end_the_chords_of_their_channel() -> Result<(), PluginError> {
    for controller in [123, 120] {
        let host = chords()?;
        let all = |channel| Message::ControlChange {
            channel,
            controller,
            value: 0.0,
        };
        process(&host, &[Event::new(0, on(60))]);
        process(
            &host,
            &[Event::new(0, Message::NoteOn(Note::new(1, 60, 1.0)))],
        );
        process(&host, &[Event::new(0, all(0))]);
        process(&host, &[Event::new(0, on(60))]);
        let sent = process(&host, &[Event::new(0, off(60))]);
        assert_eq!(
            sent,
            [60, 64, 67].map(|key| (0, off(key))),
            "controller {controller}: the key played after it holds its new chord alone"
        );
        let sent = process(
            &host,
            &[Event::new(0, Message::NoteOff(Note::new(1, 60, 0.0)))],
        );
        assert_eq!(
            sent,
            [60, 64, 67].map(|key| (0, Message::NoteOff(Note::new(1, key, 0.0)))),
            "controller {controller}: another channel's chords play on"
        );
    }
    Ok(())
}

#[test]
fn a_note_off_of_a_note_not_started_here_passes_on_alone() -> Result<(), PluginError> {
    let host = chords()?;
    let sent = process(&host, &[Event::new(7, off(60))]);
    assert_eq!(sent, [(7, off(60))]);
    Ok(())
}

#[test]
fn bypassed_the_host_s_notes_pass_on_as_they_came() -> Result<(), PluginError> {
    let host = chords()?;
    host.parameters().set_value(BYPASS, true);
    let sent = process(&host, &[Event::new(0, on(60)), Event::new(9, off(60))]);
    assert_eq!(sent, [(0, on(60)), (9, off(60))]);
    Ok(())
}

#[test]
fn other_events_pass_on_as_they_came() -> Result<(), PluginError> {
    let host = chords()?;
    let events = [
        Event::new(
            0,
            Message::ControlChange {
                channel: 0,
                controller: 1,
                value: 0.5,
            },
        ),
        Event::new(20, Message::SysEx(&[0xF0, 0x7D, 0x01, 0xF7])),
    ];
    let mut sent = host.process_events(BLOCK, &mut [], None, &events, Transport::default());
    assert!(sent.events().iter().eq(events));
    Ok(())
}
