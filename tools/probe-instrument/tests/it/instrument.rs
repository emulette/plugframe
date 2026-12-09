//! The instrument probe's notes, key, expressions, voices, bypass and presets through each format.

use plugframe::{Param, Parameter, Plugin};
use plugframe_probe_instrument::{
    GAIN, KEY, KEY_LISTEN, MARK, ProbeInstrument, SHAPE, SHAPE_LEVEL,
};

use plugframe_test_host::errors;
use plugframe_test_host::plughost::{
    Event, EventData, Events, ExpressionKind, Layout, Note, NoteExpression, StatePurpose,
};
use plugframe_test_host::{BLOCK, Bundle, Format, Play, Plugin as Hosted, SAMPLE_RATE, skip};

use crate::skipped;

pub const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe Instrument",
    clap_id: "dev.plugframe.probe.instrument",
    au_unit: "aumu:PfIn:Pfrm",
};

/// Two blocks.
const LENGTH: usize = 2 * BLOCK;

pub fn parameter<T: plugframe::Value>(param: Param<T>) -> &'static Parameter {
    &ProbeInstrument::PARAMETERS[param.index()]
}

/// The level a note of `key` played at full velocity holds, untuned, at a gain of 0 dB.
pub fn level(key: u8) -> f32 {
    (f32::from(key) + 1.0) / 128.0
}

/// A gain of `db` decibels.
fn gain(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// The instrument with a stereo output, playing each note as a level at a gain of 0 dB, as the chain's `slot`.
pub fn levels(plugin: &mut Hosted, slot: usize) {
    for (param, value) in [
        (parameter(SHAPE), SHAPE_LEVEL as f64),
        (parameter(GAIN), 0.0),
    ] {
        plugin
            .chain
            .set_parameter(slot, u64::from(param.numeric_id()), param.normalized(value))
            .expect("plughost sets the parameter");
    }
}

/// The instrument with a stereo output, playing each note as a level at a gain of 0 dB.
fn instrument(format: Format) -> Hosted {
    let mut plugin = Hosted::with_buses(&BUNDLE, format, Layout::None, Layout::Stereo);
    levels(&mut plugin, 0);
    plugin
}

pub fn events(events: &[Event<'static>]) -> Events {
    events.iter().copied().collect()
}

/// Asserts that every channel of `output` is `expected` at each frame, up to the rounding of `f32`.
pub fn assert_levels(output: &[Vec<f32>], expected: impl Fn(usize) -> f32) {
    for (index, channel) in output.iter().enumerate() {
        for (frame, &actual) in channel.iter().enumerate() {
            let expected = expected(frame);
            assert!(
                (actual - expected).abs() < 1e-5,
                "channel {index}, frame {frame}: {actual} is not {expected}"
            );
        }
    }
}

pub fn notes_play_from_their_frames_around_an_automation_split(format: Format) {
    let mut plugin = instrument(format);
    let gain_id = parameter(GAIN).numeric_id();
    let played = events(&[
        Event::note_on(10, 0, 60, 127),
        Event::note_on(50, 0, 48, 127),
        Event::note_on(100, 0, 72, 127),
        Event::note_off(300, 0, 60, 0),
        Event::note_off(450, 0, 48, 0),
        Event::note_off(600, 0, 72, 0),
    ]);
    let automation = [(gain_id, 50, parameter(GAIN).normalized(-6.0))];
    let output = plugin.play_with(Play::new(LENGTH).events(&played).automation(&automation));
    // The block splits at frame 50, where a note starts too; the notes after it come at their frames in its second part.
    let lowered = gain(-6.0);
    assert_levels(&output.channels, |frame| match frame {
        0..10 => 0.0,
        10..50 => level(60),
        50..100 => (level(60) + level(48)) * lowered,
        100..300 => (level(60) + level(48) + level(72)) * lowered,
        300..450 => (level(48) + level(72)) * lowered,
        450..600 => level(72) * lowered,
        _ => 0.0,
    });
}

pub fn a_block_of_no_frames_carries_its_events(format: Format) {
    // A block of no frames between two leaves the notes held playing.
    let mut plugin = instrument(format);
    let played = events(&[
        Event::note_on(500, 0, 60, 127),
        Event::note_off(700, 0, 60, 0),
    ]);
    let output = plugin.play_with(Play::new(LENGTH).events(&played).blocks(&[BLOCK, 0, BLOCK]));
    assert_levels(&output.channels, |frame| {
        if (500..700).contains(&frame) {
            level(60)
        } else {
            0.0
        }
    });
    skip(skipped::NO_EVENTS_IN_NO_FRAMES);
}

/// A ramp from 0 by 1/1000 a sample, a channel's, offset by `channel` tenths.
fn ramp(channel: usize) -> Vec<f32> {
    (0..LENGTH)
        .map(|frame| frame as f32 / 1_000.0 + channel as f32 / 10.0)
        .collect()
}

/// Plays `key` into the instrument, its Key set to Listen, with a note from frame 100 to 200; every channel out.
fn keyed(format: Format, key: &[Vec<f32>], layout: Layout) -> Vec<Vec<f32>> {
    let mut plugin =
        Hosted::with_buses_and_key(&BUNDLE, format, Layout::None, Layout::Stereo, layout);
    levels(&mut plugin, 0);
    let listen = parameter(KEY);
    plugin.set(listen.numeric_id(), listen.normalized(KEY_LISTEN as f64));
    let played = events(&[
        Event::note_on(100, 0, 60, 127),
        Event::note_off(200, 0, 60, 0),
    ]);
    plugin
        .play_with(Play::new(LENGTH).key(key).events(&played))
        .channels
}

fn note(frame: usize) -> f32 {
    if (100..200).contains(&frame) {
        level(60)
    } else {
        0.0
    }
}

pub fn a_mono_key_reaches_the_plugin(format: Format) {
    let key = [ramp(0)];
    let output = keyed(format, &key, Layout::Mono);
    assert_levels(&output, |frame| key[0][frame] + note(frame));
}

pub fn a_stereo_key_reaches_the_plugin(format: Format) {
    let key = [ramp(0), ramp(1)];
    let output = keyed(format, &key, Layout::Stereo);
    for (channel, key) in output.iter().zip(&key) {
        assert_levels(std::slice::from_ref(channel), |frame| {
            key[frame] + note(frame)
        });
    }
}

pub fn note_expressions_shape_the_note_of_their_id(format: Format) {
    #[cfg(target_os = "macos")]
    if matches!(format, Format::Au) {
        skip(skipped::AU_MIDI_ALONE);
    }
    let mut plugin = instrument(format);
    let note = |velocity| Note::new(0, 60, velocity).with_id(7);
    let expression =
        |kind, value| EventData::Expression(NoteExpression::new(0, 60, kind, value).with_id(7));
    let played = events(&[
        Event::new(10, EventData::NoteOn(note(1.0))),
        Event::new(20, EventData::NoteOn(Note::new(0, 60, 1.0).with_id(8))),
        Event::new(100, expression(ExpressionKind::Volume, 0.5)),
        Event::new(200, expression(ExpressionKind::Tuning, 12.0)),
        Event::new(300, EventData::NoteOff(note(0.0))),
        Event::new(400, EventData::NoteOff(Note::new(0, 60, 0.0).with_id(8))),
    ]);
    let output = plugin.play_with(Play::new(LENGTH).events(&played)).channels;
    // Two notes of one key, told apart by their ids: the expressions and the first note off are the first's alone.
    assert_levels(&output, |frame| match frame {
        0..10 => 0.0,
        10..20 => level(60),
        20..100 => 2.0 * level(60),
        100..200 => 1.5 * level(60),
        200..300 => 0.5 * level(72) + level(60),
        300..400 => level(60),
        _ => 0.0,
    });
}

pub fn a_note_past_the_voices_takes_the_oldest_s_place(format: Format) {
    let mut plugin = instrument(format);
    let keys = 40..49;
    let played: Events = keys
        .clone()
        .enumerate()
        .map(|(index, key)| Event::note_on(10 * index, 0, key, 127))
        .collect();
    let output = plugin.play_with(Play::new(BLOCK).events(&played)).channels;
    // Eight voices: the ninth note, at frame 80, takes the first's.
    assert_levels(&output, |frame| {
        let started = (frame / 10 + 1).min(keys.len());
        let playing = if frame >= 80 {
            41..49
        } else {
            40..40 + started as u8
        };
        playing.map(level).sum()
    });
}

pub fn bypassed_the_instrument_falls_silent(format: Format) {
    let mut plugin = instrument(format);
    let held = events(&[Event::note_on(0, 0, 60, 127)]);
    let output = plugin.play_with(Play::new(BLOCK).events(&held)).channels;
    assert_levels(&output, |_| level(60));
    plugin.bypass();
    let output = plugin.play_with(Play::new(LENGTH)).channels;
    // Past the crossfade the bypass switches over.
    let crossfade = (SAMPLE_RATE * 0.01) as usize + 2;
    let after: Vec<Vec<f32>> = output
        .iter()
        .map(|channel| channel[crossfade..].to_vec())
        .collect();
    assert_levels(&after, |_| 0.0);
}

pub fn the_factory_presets_are_listed_and_set_their_values(format: Format) {
    let mut plugin = instrument(format);
    let presets = plugin.factory_presets();
    let names: Vec<&str> = presets.iter().map(|preset| preset.name.as_str()).collect();
    assert_eq!(names, ["Soft", "Refused"]);
    let gain = parameter(GAIN);
    plugin.choose(&presets[0]);
    let value = plugin
        .value(gain.numeric_id())
        .expect("the gain has a value");
    assert!((value - gain.normalized(-18.0)).abs() < 1e-6);
}

pub fn a_state_saved_marked_is_refused(format: Format) {
    let mut plugin = instrument(format);
    let mark = parameter(MARK);
    plugin.set(mark.numeric_id(), 1.0);
    // The processor tells the plugin Mark's value as it plays.
    plugin.play_with(Play::new(BLOCK));
    let marked = plugin
        .chain
        .save_state(0, StatePurpose::Project)
        .expect(errors::STATE_SAVES);
    plugin.set(mark.numeric_id(), 0.0);
    plugin.play_with(Play::new(BLOCK));
    let unmarked = plugin
        .chain
        .save_state(0, StatePurpose::Project)
        .expect(errors::STATE_SAVES);
    let mut other = instrument(format);
    assert!(
        other
            .chain
            .restore_state(0, &marked, StatePurpose::Project)
            .is_err()
    );
    other
        .chain
        .restore_state(0, &unmarked, StatePurpose::Project)
        .expect(errors::STATE_RESTORES);
}

pub fn all_notes_off_and_a_choke_end_the_notes_held(format: Format) {
    skip(match format {
        Format::Clap => skipped::CLAP_NOTES_BY_KEY,
        _ => skipped::CLAP_ONLY,
    })
}

pub fn a_note_off_of_an_id_alone_ends_that_note(format: Format) {
    skip(match format {
        Format::Clap => skipped::CLAP_NOTES_BY_KEY,
        _ => skipped::CLAP_ONLY,
    })
}

pub fn a_note_held_keeps_the_plugin_awake(format: Format) {
    skip(match format {
        Format::Clap => skipped::CLAP_SLEEP_UNSEEN,
        _ => skipped::CLAP_ONLY,
    })
}
