//! The instrument probe's notes, key, expressions, voices, bypass and presets through each format.

use plugframe::{Param, Parameter, Plugin};
use plugframe_probe_instrument::{
    GAIN, KEY, KEY_LISTEN, MARK, MPE, NOTE_GAIN, ProbeInstrument, QUIET_CONTROLLER, QUIET_LEVEL,
    REMOTE_CONTROLLER, REMOTE_GAIN, SECOND_LEVEL, SHAPE, SHAPE_LEVEL, SHORT_FRAMES, SOFT_LEVEL,
};

use plugframe_test_host::plughost::{
    Event, EventData, Events, ExpressionKind, Layout, Note, NoteExpression, ParameterEvent,
    StatePurpose,
};
use plugframe_test_host::{BLOCK, Bundle, Format, Play, Plugin as Hosted, SAMPLE_RATE, eventually};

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
        plugframe_test_host::skip(
            "plughost plays an AU by MIDI 1.0, whose notes have no ids and of whose expressions only pressure comes",
        );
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

pub fn a_note_s_own_gain_takes_the_place_of_the_parameter_s(format: Format) {
    if !matches!(format, Format::Vst3) {
        plugframe_test_host::skip("VST3 hosts alone give a plugin's own note expressions");
    }
    let mut plugin = instrument(format);
    // VST3 names the plugin's own past the pressure's id, the first a plugin may have.
    let kind = ExpressionKind::Custom(100_001 + u32::from(NOTE_GAIN));
    let own = parameter(GAIN).normalized(-6.0);
    let played = events(&[
        Event::new(0, EventData::NoteOn(Note::new(0, 60, 1.0).with_id(7))),
        Event::new(0, EventData::NoteOn(Note::new(0, 48, 1.0).with_id(8))),
        Event::new(
            100,
            EventData::Expression(NoteExpression::new(0, 60, kind, own).with_id(7)),
        ),
    ]);
    let output = plugin.play_with(Play::new(LENGTH).events(&played)).channels;
    assert_levels(&output, |frame| match frame {
        0..100 => level(60) + level(48),
        _ => level(60) * gain(-6.0) + level(48),
    });
}

pub fn an_articulation_plays_as_the_nearest_the_plugin_has(format: Format) {
    if matches!(format, Format::Vst3) {
        plugframe_test_host::skip(
            "plughost gives a VST3 plugin no note expression of the articulations' ids",
        );
    }
    let mut plugin = instrument(format);
    let short = SHORT_FRAMES as usize;
    // Each note's key, frame and end, and the attribute it is tagged with: the core's second variation, its sixth,
    // which the probe has not, a trill, whose class it has not, the third short sound, and none.
    let notes = [
        (60, 0, 100, 0x10, 0x0100),
        (61, 200, 300, 0x10, 0x0500),
        (62, 400, 500, 0x13, 0x0000),
        (63, 600, 600 + 2 * short, 0x11, 0x2000),
        (64, 700 + 2 * short, 800 + 2 * short, 0x00, 0x0000),
    ];
    let mut played = Events::new();
    for (key, start, end, attribute, data) in notes {
        let on = [
            0x4090_0000 | u32::from(key) << 8 | attribute,
            0xFFFF_0000 | data,
            0,
            0,
        ];
        for event in [
            Event::new(start, EventData::Ump(on)),
            Event::note_off(end, 0, key, 0),
        ] {
            played.push(event).expect("a few events fit");
        }
    }
    let output = plugin
        .play_with(Play::new(2 * short + 2 * BLOCK).events(&played))
        .channels;
    assert_levels(&output, |frame| match frame {
        0..100 => SECOND_LEVEL * level(60),
        200..300 => level(61),
        400..500 => level(62),
        _ if (600..600 + short).contains(&frame) => level(63),
        _ if (700 + 2 * short..800 + 2 * short).contains(&frame) => level(64),
        _ => 0.0,
    });
}

pub fn mpe_s_bend_tunes_the_notes_of_its_channel_alone(format: Format) {
    let mut plugin = instrument(format);
    // VST3's note expressions, by the plugin's physical mapping; MIDI to the CLAP and the AU, whose zone this sets.
    plugin.set_mpe(true);
    plugin.set(parameter(MPE).numeric_id(), 1.0);
    // 12 semitones of the member channels' 48, down from the centre of 14 bits.
    let bend: u16 = 8192 - 8192 / 4;
    let played = events(&[
        Event::midi(0, [0xE1, (bend & 0x7F) as u8, (bend >> 7) as u8]),
        Event::note_on(0, 1, 60, 127),
        Event::note_on(0, 2, 60, 127),
        Event::note_off(300, 1, 60, 0),
        Event::note_off(300, 2, 60, 0),
    ]);
    let output = plugin.play_with(Play::new(LENGTH).events(&played)).channels;
    // The note of the bent channel a tuning of its own, the other's none.
    assert_levels(&output, |frame| match frame {
        0..300 => level(48) + level(60),
        _ => 0.0,
    });
}

pub fn bypassed_the_instrument_falls_silent(format: Format) {
    #[cfg(target_os = "macos")]
    if matches!(format, Format::Au) {
        plugframe_test_host::skip(
            "plughost refuses to bypass an AU instrument without asking the unit, where a host sets the bypass property the instrument offers, as it sets an effect's",
        );
    }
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

/// The level of a held middle C through `plugin` as its parameters and state are, Shape at Level: the first sample of a
/// block that starts it.
fn middle_c(plugin: &mut Hosted) -> f32 {
    let played = events(&[
        Event::note_on(0, 0, 60, 127),
        Event::note_off(BLOCK - 1, 0, 60, 0),
    ]);
    plugin.play_with(Play::new(BLOCK).events(&played)).channels[0][0]
}

/// The normalized value of `param` in `plugin`.
fn value_of<T: plugframe::Value>(plugin: &mut Hosted, param: Param<T>) -> f64 {
    plugin
        .value(parameter(param).numeric_id())
        .expect("plughost reads the parameter's value")
}

fn assert_value<T: plugframe::Value>(plugin: &mut Hosted, param: Param<T>, plain: f64) {
    let value = value_of(plugin, param);
    let expected = parameter(param).normalized(plain);
    assert!(
        (value - expected).abs() < 1e-6,
        "{}: {value} is not {expected}",
        parameter(param).id()
    );
}

pub fn the_factory_presets_are_listed_and_set_their_values_then_their_state(format: Format) {
    let mut plugin = Hosted::with_buses(&BUNDLE, format, Layout::None, Layout::Stereo);
    let presets = plugin.factory_presets();
    let names: Vec<&str> = presets.iter().map(|preset| preset.name.as_str()).collect();
    assert_eq!(names, ["Soft"]);
    plugin.choose(&presets[0]);
    assert_value(&mut plugin, GAIN, -18.0);
    assert_value(&mut plugin, SHAPE, SHAPE_LEVEL as f64);
    // Soft's bytes halve the level the state holds.
    let expected = level(60) * gain(-18.0) * SOFT_LEVEL;
    let actual = middle_c(&mut plugin);
    assert!(
        (actual - expected).abs() < 1e-6,
        "{actual} is not {expected}"
    );
}

pub fn a_state_saved_marked_is_refused_and_changes_nothing(format: Format) {
    let mut plugin = instrument(format);
    let gain_id = parameter(GAIN).numeric_id();
    plugin.set(gain_id, parameter(GAIN).normalized(-6.0));
    plugin.set(parameter(MARK).numeric_id(), 1.0);
    // The processor tells the plugin Mark's value as it plays.
    plugin.play_with(Play::new(BLOCK));
    let marked = plugin
        .chain
        .save_state(0, StatePurpose::Project)
        .expect("the plugin saves its state");
    plugin.set(parameter(MARK).numeric_id(), 0.0);
    plugin.play_with(Play::new(BLOCK));
    let unmarked = plugin
        .chain
        .save_state(0, StatePurpose::Project)
        .expect("the plugin saves its state");
    let mut other = instrument(format);
    let refused = other.chain.restore_state(0, &marked, StatePurpose::Project);
    // plughost restores a state into a fresh instance, which takes the plugin's place unless the restore fails: an AU's
    // refusal, which reaches plughost as no error, leaves that instance's defaults rather than the plugin's values.
    #[cfg(target_os = "macos")]
    let au = matches!(format, Format::Au);
    #[cfg(not(target_os = "macos"))]
    let au = false;
    if !au {
        // Neither the gain nor Mark the state holds was set.
        assert_value(&mut other, GAIN, 0.0);
        assert_value(&mut other, MARK, 0.0);
    }
    other
        .chain
        .restore_state(0, &unmarked, StatePurpose::Project)
        .expect("the plugin restores its state");
    assert_value(&mut other, GAIN, -6.0);
    #[cfg(target_os = "macos")]
    if au {
        plugframe_test_host::skip(
            "plughost restores an AU's state through AUAudioUnit's fullStateForDocument, which tells it no error, into a fresh instance that then takes the unit's place, where a host that sets the class info is told the unit refused it and keeps the unit as it was",
        );
    }
    assert!(refused.is_err());
}

/// Polls `plugin`'s parameter events, as plughost recorded what the plugin told it, until `done` says those taken so
/// far are all that are awaited, for up to 10 s; those taken.
fn told(plugin: &mut Hosted, done: impl Fn(&[ParameterEvent]) -> bool) -> Vec<ParameterEvent> {
    let mut taken = Vec::new();
    eventually("plughost reports what the plugin told it", || {
        taken.extend(
            plugin
                .chain
                .take_parameter_events(0)
                .expect("plughost reports what the plugin told it")
                .events,
        );
        done(&taken).then(|| taken.clone())
    })
}

pub fn an_edit_outside_the_editor_reaches_the_host_as_a_gesture(format: Format) {
    let mut plugin = instrument(format);
    let gain = u64::from(parameter(GAIN).numeric_id());
    // What plughost recorded as the plugin was set up is not the edit's.
    plugin.play_with(Play::new(BLOCK));
    let _ = plugin
        .chain
        .take_parameter_events(0)
        .expect("plughost reports what the plugin told it");
    // The processor edits the gain at the change that turns the remote controller on.
    let turned_on = events(&[Event::control_change(0, 0, REMOTE_CONTROLLER, 127)]);
    plugin.play_with(Play::new(BLOCK).events(&turned_on));
    let ended = |events: &[ParameterEvent]| events.contains(&ParameterEvent::EndEdit { id: gain });
    let gain_events: Vec<ParameterEvent> = told(&mut plugin, ended)
        .into_iter()
        .filter(|event| match event {
            ParameterEvent::BeginEdit { id }
            | ParameterEvent::EndEdit { id }
            | ParameterEvent::Value { id, .. } => *id == gain,
            _ => false,
        })
        .collect();
    let normalized = parameter(GAIN).normalized(REMOTE_GAIN);
    assert_eq!(gain_events.len(), 3, "{gain_events:?}");
    assert_eq!(gain_events[0], ParameterEvent::BeginEdit { id: gain });
    assert!(
        matches!(gain_events[1], ParameterEvent::Value { id, normalized: value } if id == gain && (value - normalized).abs() < 1e-6),
        "{gain_events:?}"
    );
    assert_eq!(gain_events[2], ParameterEvent::EndEdit { id: gain });
    assert_value(&mut plugin, GAIN, REMOTE_GAIN);
}

pub fn a_setting_changed_outside_the_editor_marks_the_state_changed(format: Format) {
    let mut plugin = instrument(format);
    // Nothing marks the state changed before the quiet controller does: not the plugin's setting up, nor an edit.
    // The edit reaches the host on its main thread as a notice does, so once the edit has, a notice from before
    // would have too.
    let gain_id = u64::from(parameter(GAIN).numeric_id());
    let edit = events(&[Event::control_change(0, 0, REMOTE_CONTROLLER, 127)]);
    plugin.play_with(Play::new(BLOCK).events(&edit));
    let before = told(&mut plugin, |events| {
        events.contains(&ParameterEvent::EndEdit { id: gain_id })
    });
    assert!(
        !before.contains(&ParameterEvent::Dirty { dirty: true }),
        "{before:?}"
    );
    // The processor sets the state's level and tells the host at the change that turns the quiet controller on: the
    // output falls from that frame.
    let turned_on = events(&[
        Event::note_on(0, 0, 60, 127),
        Event::control_change(100, 0, QUIET_CONTROLLER, 127),
        Event::note_off(BLOCK - 1, 0, 60, 0),
    ]);
    let output = plugin.play_with(Play::new(BLOCK).events(&turned_on));
    let edited = level(60) * gain(REMOTE_GAIN);
    assert_levels(&output.channels, |frame| match frame {
        0..100 => edited,
        _ if frame < BLOCK - 1 => edited * QUIET_LEVEL,
        _ => 0.0,
    });
    told(&mut plugin, |events| {
        events.contains(&ParameterEvent::Dirty { dirty: true })
    });
    let expected = edited * QUIET_LEVEL;
    let actual = middle_c(&mut plugin);
    assert!(
        (actual - expected).abs() < 1e-6,
        "{actual} is not {expected}"
    );
}
