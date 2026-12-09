//! The synth through each format: plughost plays it notes and MIDI as a host's track does, block by block.

use plugframe::Plugin;
use plugframe_example_synth::{ATTACK, BEND_RANGE, RELEASE, Synth, WAVEFORM};
use plugframe_test_host::plughost::{
    BlockContext, Event, EventData, Events, ExpressionKind, Layout, Note, NoteExpression, Transport,
};
use plugframe_test_host::{BLOCK, Bundle, Format, Plugin as Hosted, SAMPLE_RATE, errors};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Synth",
    clap_id: "dev.plugframe.example.synth",
    au_unit: "aumu:PfSy:Pfrm",
};

/// A quarter of a second: past a block's end, and long enough to measure a pitch.
const LENGTH: usize = 12_000;
/// The frame the notes start at, within the second block.
const START: usize = 700;
/// The A above middle C, 440 Hz.
const A4: u8 = 69;

/// The synth in a chain of its own, its output stereo and without an input, as an instrument track has it, playing a
/// sine that rises in 1 ms.
fn synth(format: Format) -> Hosted {
    // Made without audio, then set up as an instrument: test-host's own set-up gives the output an input of its layout.
    let mut plugin = Hosted::with_layout(&BUNDLE, format, Layout::None);
    let config = plugin
        .chain
        .main_bus_config(SAMPLE_RATE, BLOCK, Layout::None, &[Layout::Stereo])
        .expect(errors::PLUGIN_LOADS);
    plugin
        .chain
        .prepare_audio(&config)
        .expect(errors::PLUGIN_LOADS);
    set(&mut plugin, format, WAVEFORM.index(), 0.0);
    set(&mut plugin, format, ATTACK.index(), 1.0);
    plugin
}

/// Sets the parameter at `index` to its plain value `plain`: plughost's value is a VST3 parameter's normalized value,
/// and a CLAP parameter's plain value's place between its least and its most.
fn set(plugin: &mut Hosted, format: Format, index: usize, plain: f64) {
    let parameter = &Synth::PARAMETERS[index];
    let value = match format {
        Format::Clap => {
            let (least, most) = parameter.bounds();
            (plain - least) / (most - least)
        }
        _ => parameter.normalized(plain),
    };
    plugin.set(parameter.numeric_id(), value);
}

/// Plays `length` frames with `events`, at their frames from the first; the stereo output's left and right.
fn play(plugin: &mut Hosted, length: usize, events: &[Event<'static>]) -> [Vec<f32>; 2] {
    let mut output = [Vec::with_capacity(length), Vec::with_capacity(length)];
    let mut produced = Events::for_block();
    for start in (0..length).step_by(BLOCK) {
        let frames = BLOCK.min(length - start);
        let block: Events = events
            .iter()
            .filter(|event| (start..start + frames).contains(&event.offset))
            .map(|event| event.at(event.offset - start))
            .collect();
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        let context = BlockContext::new(frames).with_transport(Transport::new(start as i64, true));
        plugin
            .chain
            .process_audio_f32(
                &context,
                &[],
                &mut [&mut left, &mut right],
                &[],
                &block,
                &mut produced,
            )
            .expect(errors::PLUGIN_PROCESSES);
        output[0].extend_from_slice(&left);
        output[1].extend_from_slice(&right);
    }
    output
}

fn note_on(offset: usize, key: u8, velocity: f64) -> Event<'static> {
    Event::new(offset, EventData::NoteOn(Note::new(0, key, velocity)))
}

/// The pitch of `samples`, a sine: the cycles between its first and last rising zero crossings over the time between
/// them, each crossing found between its samples.
fn pitch(samples: &[f32]) -> f64 {
    let crossings: Vec<f64> = samples
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(frame, pair)| frame as f64 + f64::from(pair[0] / (pair[0] - pair[1])))
        .collect();
    let (Some(first), Some(last)) = (crossings.first(), crossings.last()) else {
        return 0.0;
    };
    (crossings.len() - 1) as f64 * SAMPLE_RATE / (last - first)
}

/// The highest magnitude in `samples`.
fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0, |peak, sample| peak.max(sample.abs()))
}

/// Asserts that `pitch` is within a cent of `expected`.
fn assert_pitch(pitch: f64, expected: f64) {
    assert!(
        (pitch / expected).log2().abs() * 1_200.0 < 1.0,
        "{pitch} Hz is not {expected} Hz"
    );
}

pub fn a_note_plays_from_its_frame_at_its_key_s_pitch(format: Format) {
    let mut plugin = synth(format);
    let [left, right] = play(&mut plugin, LENGTH, &[note_on(START, A4, 1.0)]);
    assert!(
        left[..START].iter().all(|&sample| sample == 0.0),
        "silent before the note"
    );
    assert!(
        peak(&left[START..START + 10]) > 0.0,
        "sounding from its frame"
    );
    assert_eq!(left, right, "a note centred plays alike in both speakers");
    assert_pitch(pitch(&left[START + 480..]), 440.0);
}

pub fn a_note_s_velocity_sets_its_level(format: Format) {
    let mut loud = synth(format);
    let [loud, _] = play(&mut loud, LENGTH, &[note_on(START, A4, 1.0)]);
    let mut soft = synth(format);
    let [soft, _] = play(&mut soft, LENGTH, &[note_on(START, A4, 0.5)]);
    let ratio = peak(&soft[START + 480..]) / peak(&loud[START + 480..]);
    assert!((ratio - 0.5).abs() < 0.01, "{ratio} is not half");
}

pub fn a_note_ends_through_its_release(format: Format) {
    let mut plugin = synth(format);
    set(&mut plugin, format, RELEASE.index(), 50.0);
    let end = START + 4_800;
    let release = (0.05 * SAMPLE_RATE) as usize;
    let events = [
        note_on(START, A4, 1.0),
        Event::new(end, EventData::NoteOff(Note::new(0, A4, 0.0))),
    ];
    let [left, _] = play(&mut plugin, LENGTH, &events);
    let held = peak(&left[end - 480..end]);
    // Over a cycle and more of the sine, 109 samples.
    let releasing = peak(&left[end + release / 2 - 60..end + release / 2 + 60]);
    assert!(
        (releasing / held - 0.5).abs() < 0.05,
        "half way through its release, {releasing} is not half of {held}"
    );
    assert!(
        left[end + release + 1..]
            .iter()
            .all(|&sample| sample == 0.0),
        "silent after its release"
    );
}

pub fn the_pitch_bend_tunes_the_channel_s_notes(format: Format) {
    let mut plugin = synth(format);
    set(&mut plugin, format, BEND_RANGE.index(), 2.0);
    // Half way up: 8192 + 4096, a semitone of the bend range of 2.
    let bend = 8_192 + 4_096u16;
    let events = [
        Event::midi(0, [0xE0, (bend & 0x7F) as u8, (bend >> 7) as u8]),
        note_on(START, A4, 1.0),
    ];
    let [left, _] = play(&mut plugin, LENGTH, &events);
    assert_pitch(pitch(&left[START + 480..]), 440.0 * 2f64.powf(1.0 / 12.0));
}

pub fn a_note_s_tuning_expression_tunes_it(format: Format) {
    let mut plugin = synth(format);
    let id = 7;
    let tuned = START + 4_800;
    let events = [
        Event::new(START, EventData::NoteOn(Note::new(0, A4, 1.0).with_id(id))),
        Event::new(
            tuned,
            EventData::Expression(
                NoteExpression::new(0, A4, ExpressionKind::Tuning, 12.0).with_id(id),
            ),
        ),
    ];
    let [left, _] = play(&mut plugin, LENGTH, &events);
    assert_pitch(pitch(&left[START + 480..tuned]), 440.0);
    assert_pitch(pitch(&left[tuned + 1..]), 880.0);
}
