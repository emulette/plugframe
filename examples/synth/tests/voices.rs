//! What the bundles do not show: the voices a note takes, which notes a note off and an expression name, the notes MIDI's
//! "all notes off" ends, and a mono output.

use plugframe::testing::TestHost;
use plugframe::{
    Buses, Event, Expression, Layout, Message, Note, NoteExpression, PluginError, ProcessMode,
    Transport,
};
use plugframe_example_synth::{ATTACK, RELEASE, Synth, VOICES, WAVEFORM};

const SAMPLE_RATE: f64 = 48_000.0;
const MAX_FRAMES: usize = 1_024;
/// The frames a block of the tests has: longer than the shortest release, 5 ms.
const BLOCK: usize = 1_000;

/// The synth at 48 kHz, its sine rising in 1 ms and falling in 5, active.
fn synth() -> Result<TestHost<Synth>, PluginError> {
    active(TestHost::<Synth>::new())
}

fn active(host: TestHost<Synth>) -> Result<TestHost<Synth>, PluginError> {
    host.parameters().set_value(WAVEFORM, 0);
    host.parameters().set_value(ATTACK, 1.0);
    host.parameters().set_value(RELEASE, 5.0);
    host.activate(SAMPLE_RATE, MAX_FRAMES, ProcessMode::Realtime)?;
    Ok(host)
}

/// Plays a block with `events`; its left and right.
fn play(host: &TestHost<Synth>, events: &[Event<'_>]) -> (Vec<f32>, Vec<f32>) {
    let (mut left, mut right) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    host.process_events(
        BLOCK,
        &mut [&mut left, &mut right],
        None,
        events,
        Transport::default(),
    );
    (left, right)
}

fn silent(samples: &[f32]) -> bool {
    samples.iter().all(|&sample| sample == 0.0)
}

fn note_on(offset: usize, key: u8) -> Event<'static> {
    Event::new(offset, Message::NoteOn(Note::new(0, key, 1.0)))
}

fn note_off(offset: usize, key: u8) -> Event<'static> {
    Event::new(offset, Message::NoteOff(Note::new(0, key, 0.0)))
}

#[test]
fn a_note_past_the_voices_takes_the_oldest_s_voice() -> Result<(), PluginError> {
    let host = synth()?;
    let keys = 40..40 + VOICES as u8 + 1;
    let started: Vec<Event<'_>> = keys
        .clone()
        .enumerate()
        .map(|(frame, key)| note_on(frame, key))
        .collect();
    play(&host, &started);
    // Ending every note but the first leaves nothing playing: the last note took the first's voice.
    let ended: Vec<Event<'_>> = keys.skip(1).map(|key| note_off(0, key)).collect();
    play(&host, &ended);
    let (left, right) = play(&host, &[]);
    assert!(silent(&left) && silent(&right));
    Ok(())
}

#[test]
fn a_note_off_of_an_id_ends_that_note_alone() -> Result<(), PluginError> {
    let host = synth()?;
    let on = |id| Event::new(0, Message::NoteOn(Note::new(0, 60, 1.0).with_id(id)));
    let off = |id| Event::new(0, Message::NoteOff(Note::new(0, 60, 0.0).with_id(id)));
    play(&host, &[on(1), on(2)]);
    play(&host, &[off(1)]);
    let (left, _) = play(&host, &[]);
    assert!(!silent(&left), "the note of id 2 plays on");
    play(&host, &[off(2)]);
    let (left, _) = play(&host, &[]);
    assert!(silent(&left));
    Ok(())
}

#[test]
fn expressions_change_the_note_they_name() -> Result<(), PluginError> {
    let host = synth()?;
    let express = |key, kind, value| {
        Event::new(
            0,
            Message::Expression(NoteExpression::new(0, key, kind, value)),
        )
    };
    play(
        &host,
        &[
            note_on(0, 60),
            note_on(0, 72),
            express(60, Expression::Pan, 0.0),
            express(72, Expression::Volume, 0.0),
        ],
    );
    // The note of key 60 is panned hard left, and the note of key 72 is silenced.
    let (left, right) = play(&host, &[]);
    assert!(silent(&right));
    assert!(!silent(&left));
    Ok(())
}

#[test]
fn all_notes_off_ends_the_channel_s_notes() -> Result<(), PluginError> {
    let host = synth()?;
    play(&host, &[note_on(0, 60), note_on(0, 64)]);
    let all_notes_off = Message::ControlChange {
        channel: 0,
        controller: 123,
        value: 0.0,
    };
    play(&host, &[Event::new(0, all_notes_off)]);
    let (left, _) = play(&host, &[]);
    assert!(silent(&left));
    Ok(())
}

#[test]
fn a_mono_output_plays_the_notes_whole() -> Result<(), PluginError> {
    let stereo = synth()?;
    let mono = active(TestHost::<Synth>::new().with_buses(Buses::instrument(Layout::Mono)))?;
    let (left, _) = play(&stereo, &[note_on(10, 69)]);
    let mut samples = vec![0.0; BLOCK];
    mono.process_events(
        BLOCK,
        &mut [&mut samples],
        None,
        &[note_on(10, 69)],
        Transport::default(),
    );
    assert_eq!(samples, left);
    Ok(())
}

#[test]
fn a_reset_silences_every_voice() -> Result<(), PluginError> {
    let host = synth()?;
    play(&host, &[note_on(0, 60)]);
    host.reset();
    let (left, _) = play(&host, &[]);
    assert!(silent(&left));
    Ok(())
}
