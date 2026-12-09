//! The MIDI effect probe's transposing, passing on, delay, echo and bypass through each format.

use std::thread;
use std::time::{Duration, Instant};

use plugframe::{Param, Parameter, Plugin};
use plugframe_probe_midi::{DELAY, ECHO, ProbeMidi, TRANSPOSE};

use plugframe_test_host::plughost::{Event, EventData, Events, Layout};
use plugframe_test_host::{BLOCK, Bundle, Format, Play, Plugin as Hosted, skip};

use crate::skipped;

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
/// data whole. Each format gives the notes in its own form, which this reads alike.
fn heard(events: &Events) -> Vec<(usize, Vec<u8>)> {
    events
        .iter()
        .map(|event| {
            let bytes = match event.data {
                EventData::SysEx(bytes) => bytes.to_vec(),
                data => data
                    .to_midi()
                    .expect("an event the probe sends has a MIDI form")
                    .to_vec(),
            };
            (event.offset, bytes)
        })
        .collect()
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

/// What a plugin hears of `expected` through VST3, whose host gives controllers, channel pressure and pitch bend as
/// changes of the parameters the plugin maps them to (`IMidiMapping`): plughost, as VST3 plugins may ramp between a
/// parameter's points, keeps the previous value up to the frame before a change after the start of a block, and
/// plugframe passes that point on as a message of its own. `delay` is how much later than played the plugin sends.
fn as_heard(
    format: Format,
    expected: Vec<(usize, Vec<u8>)>,
    delay: usize,
) -> Vec<(usize, Vec<u8>)> {
    if !matches!(format, Format::Vst3) {
        return expected;
    }
    // Each mapped controller's last value and the offset it came at, from the start.
    let mut last: Vec<(Vec<u8>, Vec<u8>, Option<usize>)> = Vec::new();
    let mut heard = Vec::new();
    for (offset, bytes) in expected {
        let kind = match bytes[0] & 0xF0 {
            0xB0 => Some(bytes[..2].to_vec()),
            0xD0 | 0xE0 => Some(bytes[..1].to_vec()),
            _ => None,
        };
        if let Some(kind) = kind {
            let at = match last.iter().position(|(held, ..)| *held == kind) {
                Some(at) => at,
                None => {
                    let initial = match bytes[0] & 0xF0 {
                        0xB0 => vec![bytes[0], bytes[1], 0],
                        0xD0 => vec![bytes[0], 0, 0],
                        _ => vec![bytes[0], 0, 64],
                    };
                    last.push((kind, initial, None));
                    last.len() - 1
                }
            };
            let played = offset - delay;
            let (_, previous, previous_offset) = &last[at];
            let queued_before = previous_offset
                .is_some_and(|before| before / BLOCK == played / BLOCK && before + 1 >= played);
            if !played.is_multiple_of(BLOCK) && !queued_before {
                heard.push((offset - 1, previous.clone(), true));
            }
            last[at].1 = bytes.clone();
            last[at].2 = Some(played);
        }
        heard.push((offset, bytes, false));
    }
    // The points that hold come before what else comes at their frame.
    heard.sort_by_key(|(offset, _, hold)| (*offset, !*hold));
    heard
        .into_iter()
        .map(|(offset, bytes, _)| (offset, bytes))
        .collect()
}

/// Polls until `poll` gives something, for up to 10 s.
fn eventually<T>(what: &str, mut poll: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(polled) = poll() {
            return polled;
        }
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(20));
    }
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
    assert_eq!(output, as_heard(format, expected, 0));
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
    assert_eq!(sent(&mut plugin, &played), as_heard(format, expected, 0));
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
    let output = heard(&plugin.play_with(Play::new(LENGTH).events(&played)).events);
    assert_eq!(
        output,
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
    assert_eq!(output, as_heard(format, expected, 64));
}

pub fn bypassed_the_events_pass_on_delayed_and_the_notes_left_playing_end(format: Format) {
    let mut plugin = delayed(format);
    let transpose = parameter(TRANSPOSE);
    plugin.set(transpose.numeric_id(), transpose.normalized(12.0));
    let started = events(&[Event::note_on(0, 0, 60, 100)]);
    let output = heard(&plugin.play_with(Play::new(BLOCK).events(&started)).events);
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

pub fn a_block_of_no_frames_carries_its_events(format: Format) {
    // A block of no frames between two keeps what the plugin is to send later.
    let mut plugin = delayed(format);
    let played = events(&[Event::note_on(500, 0, 60, 100)]);
    let output = plugin.play_with(Play::new(LENGTH).events(&played).blocks(&[BLOCK, 0, BLOCK]));
    assert_eq!(heard(&output.events), [note_on(564, 60, 100)]);
    skip(skipped::NO_EVENTS_IN_NO_FRAMES);
}
