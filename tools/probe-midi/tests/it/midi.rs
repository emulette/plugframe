//! The MIDI effect probe's transposing, passing on, delay, echo and bypass through each format.

use plugframe::{Param, Parameter, Plugin};
use plugframe_probe_midi::{DELAY, DRY, DRY_OUTPUT, ECHO, ProbeMidi, TRANSPOSE};

use plugframe_test_host::plughost::{AudioDirection, Event, EventData, Events, Layout};
use plugframe_test_host::{BLOCK, Bundle, Format, Play, Plugin as Hosted, eventually, skip};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe MIDI",
    clap_id: "dev.plugframe.probe.midi",
    au_unit: "aumi:PfMi:Pfrm",
};

/// Two blocks.
const LENGTH: usize = 2 * BLOCK;

fn parameter<T: plugframe::Value>(param: Param<T>) -> &'static Parameter {
    &ProbeMidi::PARAMETERS[param.index()]
}

/// The MIDI effect, without audio, as a host that takes its notes and MIDI out of it makes it.
fn midi(format: Format) -> Hosted {
    Hosted::with_buses(&BUNDLE, format, Layout::None, Layout::None)
}

/// `events` in a container plughost plays.
fn events(events: &[Event<'static>]) -> Events {
    events.iter().copied().collect()
}

/// Each event as MIDI's bytes, at its offset: a note, an expression or a message as MIDI 1.0 gives it, system exclusive
/// data whole. Each format gives the notes in its own form, which this reads alike, and an AU's system exclusive data
/// comes in MIDI 2.0's packets of up to 6 bytes, which this joins.
fn heard(events: &Events) -> Vec<(usize, Vec<u8>)> {
    let mut heard: Vec<(usize, Vec<u8>)> = Vec::new();
    for event in events {
        let bytes = match event.data {
            EventData::SysEx(bytes) => bytes.to_vec(),
            EventData::Ump([first, second, ..]) if first >> 28 == 0x3 => {
                let [_, status, a, b] = first.to_be_bytes();
                let data = [&[a, b][..], &second.to_be_bytes()].concat();
                let data = &data[..usize::from(status & 0x0F)];
                // The start of a message, or the whole of one, and the end of one.
                if matches!(status >> 4, 0 | 1) {
                    heard.push((event.offset, vec![0xF0]));
                }
                let (_, message) = heard.last_mut().expect("a message starts with its start");
                message.extend_from_slice(data);
                if matches!(status >> 4, 0 | 3) {
                    message.push(0xF7);
                }
                continue;
            }
            data => data
                .to_midi()
                .expect("each event the plugin sends has a MIDI form")
                .to_vec(),
        };
        heard.push((event.offset, bytes));
    }
    heard
}

fn note_on(offset: usize, key: u8, velocity: u8) -> (usize, Vec<u8>) {
    (offset, vec![0x90, key, velocity])
}

fn note_off(offset: usize, key: u8) -> (usize, Vec<u8>) {
    (offset, vec![0x80, key, 0])
}

/// Plays `played` over `LENGTH` frames; what the plugin sent.
fn sent(plugin: &mut Hosted, played: &[Event<'static>]) -> Vec<(usize, Vec<u8>)> {
    let played = events(played);
    heard(&plugin.play_with(Play::new(LENGTH).events(&played)).events)
}

/// The probe with its Delay set to 64 samples, the host told of the latency and prepared for it.
fn delayed(format: Format) -> Hosted {
    let mut plugin = midi(format);
    let delay = parameter(DELAY);
    plugin.set(delay.numeric_id(), delay.normalized(1.0));
    eventually("the host is told of the delay's latency", || {
        plugin.latency_told().then_some(())
    });
    assert_eq!(plugin.take_restart(), 64);
    plugin
}

pub fn notes_are_transposed_and_other_messages_pass_on_at_their_offsets(format: Format) {
    let mut plugin = midi(format);
    let transpose = parameter(TRANSPOSE);
    plugin.set(transpose.numeric_id(), transpose.normalized(2.0));
    let output = sent(
        &mut plugin,
        &[
            Event::note_on(10, 0, 60, 100),
            Event::control_change(20, 0, 7, 99),
            Event::midi(30, [0xE0, 16, 78]),
            Event::midi(40, [0xD0, 33, 0]),
            Event::midi(50, [0xC0, 5, 0]),
            Event::midi(55, [0xA0, 60, 70]),
            Event::note_off(600, 0, 60, 0),
        ],
    );
    let mut expected = vec![
        note_on(10, 62, 100),
        (20, vec![0xB0, 7, 99]),
        (30, vec![0xE0, 16, 78]),
        (40, vec![0xD0, 33, 0]),
        (50, vec![0xC0, 5, 0]),
        (55, vec![0xA0, 62, 70]),
        note_off(600, 62),
    ];
    // A VST3 host gives a plugin no program change: plugframe maps none to a parameter, as the program changes'
    // parameter is the host's choice of preset.
    if matches!(format, Format::Vst3) {
        expected.retain(|(_, bytes)| bytes[0] & 0xF0 != 0xC0);
    }
    assert_eq!(output, expected);
}

pub fn controllers_pressure_and_bend_pass_on_each_at_its_offset(format: Format) {
    let mut plugin = midi(format);
    let played = [
        Event::control_change(0, 0, 1, 10),
        Event::control_change(100, 0, 1, 64),
        Event::midi(150, [0xE0, 0, 0]),
        Event::control_change(200, 0, 1, 127),
        Event::midi(250, [0xD0, 90, 0]),
        Event::midi(300, [0xE0, 0, 64]),
        Event::control_change(400, 3, 74, 1),
        Event::midi(510, [0xE3, 127, 127]),
        Event::control_change(511, 0, 1, 0),
        Event::control_change(512, 15, 127, 33),
    ];
    let expected: Vec<(usize, Vec<u8>)> = played
        .iter()
        .map(|event| (event.offset, event.data.to_midi().unwrap().to_vec()))
        .collect();
    assert_eq!(sent(&mut plugin, &played), expected);
}

/// A controller of 32 bits and one of a note alone, which MIDI 1.0 has not, through the formats that carry MIDI 2.0.
pub fn midi_2_0_passes_on_with_its_finer_values(format: Format) {
    if matches!(format, Format::Vst3) {
        skip("a VST3 host gives a plugin no MIDI 2.0");
    }
    let mut plugin = midi(format);
    let transpose = parameter(TRANSPOSE);
    plugin.set(transpose.numeric_id(), transpose.normalized(2.0));
    let played = events(&[
        Event::new(20, EventData::Ump([0x40B0_0700, 0x1234_5678, 0, 0])),
        Event::new(300, EventData::Ump([0x4010_3CC8, 0xC000_0000, 0, 0])),
    ]);
    let output = plugin.play_with(Play::new(LENGTH).events(&played)).events;
    let sent: Vec<_> = output
        .iter()
        .map(|event| match event.data {
            EventData::Ump([first, value, ..]) => (event.offset, first, value),
            data => panic!("MIDI 2.0 comes back as it: {data:?}"),
        })
        .collect();
    let expected = [
        (20, 0x40B0_0700, 0x1234_5678u32),
        (300, 0x4010_3EC8, 0xC000_0000),
    ];
    assert_eq!(sent.len(), expected.len(), "{sent:?}");
    for ((offset, first, value), wanted) in sent.into_iter().zip(expected) {
        assert_eq!((offset, first), (wanted.0, wanted.1));
        // Well within a step of MIDI 1.0's, 2^25: a message's value has 24 of the 32 bits.
        assert!(value.abs_diff(wanted.2) < 1 << 8, "{value:08X}");
    }
}

/// The events `played` gave through the plugin's MIDI output at `output`.
fn through(played: &Events, output: u8) -> Vec<(usize, Vec<u8>)> {
    let port = usize::from(output);
    let events: Events = played.iter().filter(|event| event.port == port).collect();
    heard(&events)
}

pub fn the_dry_output_sends_what_came_beside_the_main_one(format: Format) {
    let mut plugin = delayed(format);
    let names: Vec<String> = plugin
        .chain
        .event_ports(0)
        .expect("plughost loads the plugin")
        .into_iter()
        .filter(|port| port.direction == AudioDirection::Output)
        .map(|port| port.name)
        .collect();
    assert_eq!(names, ProbeMidi::MIDI_OUTPUTS);
    let transpose = parameter(TRANSPOSE);
    plugin.set(transpose.numeric_id(), transpose.normalized(2.0));
    let dry = parameter(DRY).numeric_id();
    let played = events(&[
        Event::note_on(0, 0, 60, 100),
        Event::note_on(200, 0, 62, 100),
        Event::control_change(210, 0, 7, 99),
        Event::note_off(250, 0, 60, 0),
        Event::note_off(400, 0, 62, 0),
        Event::control_change(410, 0, 7, 98),
    ]);
    // Dry on from frame 100 to frame 300: the note started in it ends on its output.
    let automation = [(dry, 100, 1.0), (dry, 300, 0.0)];
    let output = plugin
        .play_with(Play::new(LENGTH).events(&played).automation(&automation))
        .events;
    assert_eq!(
        through(&output, 0),
        [
            note_on(64, 62, 100),
            note_on(264, 64, 100),
            (274, vec![0xB0, 7, 99]),
            note_off(314, 62),
            note_off(464, 64),
            (474, vec![0xB0, 7, 98]),
        ]
    );
    assert_eq!(
        through(&output, DRY_OUTPUT),
        [
            note_on(264, 62, 100),
            (274, vec![0xB0, 7, 99]),
            note_off(314, 60),
            note_off(464, 62),
        ]
    );
}

pub fn what_the_plugin_sends_comes_in_the_order_of_its_offsets(format: Format) {
    let mut plugin = midi(format);
    plugin.set(parameter(ECHO).numeric_id(), 1.0);
    let output = sent(
        &mut plugin,
        &[
            Event::note_on(0, 0, 60, 100),
            Event::note_on(16, 0, 64, 100),
            Event::note_off(40, 0, 60, 0),
            Event::note_off(48, 0, 64, 0),
            Event::note_on(500, 0, 67, 100),
            Event::note_on(520, 0, 69, 100),
            Event::note_off(530, 0, 67, 0),
            Event::note_off(560, 0, 69, 0),
        ],
    );
    // Each note again 32 frames later an octave up at half its velocity, those of a block's last frames in the next.
    assert_eq!(
        output,
        [
            note_on(0, 60, 100),
            note_on(16, 64, 100),
            note_on(32, 72, 50),
            note_off(40, 60),
            note_on(48, 76, 50),
            note_off(48, 64),
            note_off(72, 72),
            note_off(80, 76),
            note_on(500, 67, 100),
            note_on(520, 69, 100),
            note_off(530, 67),
            note_on(532, 79, 50),
            note_on(552, 81, 50),
            note_off(560, 69),
            note_off(562, 79),
            note_off(592, 81),
        ]
    );
}

pub fn a_note_s_echo_ends_with_it_whatever_echo_is_then(format: Format) {
    let mut plugin = midi(format);
    let echo = parameter(ECHO).numeric_id();
    let played = events(&[
        Event::note_on(0, 0, 60, 100),
        Event::note_on(200, 0, 62, 100),
        Event::note_off(250, 0, 60, 0),
        Event::note_off(400, 0, 62, 0),
    ]);
    // Echo on from frame 100 to frame 300: the note started before ends without an echo, the one started in it with
    // its echo.
    let automation = [(echo, 100, 1.0), (echo, 300, 0.0)];
    let output = heard(
        &plugin
            .play_with(Play::new(LENGTH).events(&played).automation(&automation))
            .events,
    );
    assert_eq!(
        output,
        [
            note_on(0, 60, 100),
            note_on(200, 62, 100),
            note_on(232, 74, 50),
            note_off(250, 60),
            note_off(400, 62),
            note_off(432, 74),
        ]
    );
}

pub fn system_exclusive_data_passes_on_whole(format: Format) {
    let mut plugin = midi(format);
    let short = [0xF0, 0x7D, 0x01, 0x02, 0x03, 0xF7];
    let long: Vec<u8> = [0xF0]
        .into_iter()
        .chain((0..1_000).map(|index| (index % 128) as u8))
        .chain([0xF7])
        .collect();
    let played = [
        Event::note_on(1, 0, 60, 100),
        Event::sysex(5, &short),
        Event::sysex(300, &long),
        Event::sysex(700, &short),
    ];
    let played: Events = played.iter().copied().collect();
    assert_eq!(
        heard(&plugin.play_with(Play::new(LENGTH).events(&played)).events),
        [
            note_on(1, 60, 100),
            (5, short.to_vec()),
            (300, long),
            (700, short.to_vec())
        ]
    );
}

pub fn a_delay_sends_everything_later_and_tells_the_host_its_latency(format: Format) {
    let mut plugin = delayed(format);
    let output = sent(
        &mut plugin,
        &[
            Event::note_on(10, 0, 60, 100),
            Event::control_change(470, 0, 1, 5),
            Event::note_off(480, 0, 60, 0),
        ],
    );
    let expected = vec![
        note_on(74, 60, 100),
        (534, vec![0xB0, 1, 5]),
        note_off(544, 60),
    ];
    assert_eq!(output, expected);
}

pub fn bypassed_the_events_pass_on_delayed_and_the_notes_left_playing_end(format: Format) {
    let mut plugin = delayed(format);
    let transpose = parameter(TRANSPOSE);
    plugin.set(transpose.numeric_id(), transpose.normalized(12.0));
    // Two blocks, so that the host has moved its position and the next play, from 0 again, starts over: the bypass then
    // starts with it, not the latency later.
    let started = events(&[Event::note_on(0, 0, 60, 100)]);
    let output = heard(
        &plugin
            .play_with(Play::new(2 * BLOCK).events(&started))
            .events,
    );
    assert_eq!(output, [note_on(64, 72, 100)]);
    plugin.bypass();
    // The note the plugin left playing ends as the bypass starts; the host's pass on as they came, delayed.
    let output = sent(
        &mut plugin,
        &[
            Event::note_on(10, 0, 62, 100),
            Event::note_off(100, 0, 62, 0),
        ],
    );
    assert_eq!(
        output,
        [note_off(0, 72), note_on(74, 62, 100), note_off(164, 62)]
    );
}
