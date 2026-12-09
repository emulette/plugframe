//! The MIDI effect probe before the instrument probe in a chain: what the MIDI effect sends, which the test reads from
//! its slot, plays the instrument; and the events a block holds, as plughost counts them in each slot.
//!
//! plughost takes a block of at most `MAX_BLOCK_EVENTS` events, automation points among them, and `MAX_BLOCK_SYSEX_BYTES`
//! of system exclusive data, at the chain's input, every event input and every slot's automation counted together;
//! from the second slot on, the events the slot before sent count with those the slot takes from the chain's input and
//! its automation points, and a block past them in that slot fails, and the blocks after it until the chain is reset.
//! It is no part of plugframe's contract, whose block holds as many events either way: these tests judge the probes
//! within it.

use plugframe::Plugin;
use plugframe_probe_instrument::GAIN;
use plugframe_probe_midi::{ECHO, ProbeMidi, TRANSPOSE};

use plugframe_test_host::plughost::{
    self, AutomationEvent, BlockContext, Event, EventInputRoute, EventSource, Events, Layout,
    MAX_BLOCK_EVENTS, MAX_BLOCK_SYSEX_BYTES, ParameterChange,
};
use plugframe_test_host::{BLOCK, Bundle, Format, Play, Plugin as Hosted, SAMPLE_RATE, errors};

use crate::instrument::{self, assert_levels, events, level, levels};

const MIDI: Bundle = Bundle {
    name: "plugframe Probe MIDI",
    clap_id: "dev.plugframe.probe.midi",
    au_unit: "aumi:PfMi:Pfrm",
};

/// The MIDI effect probe, then the instrument probe playing each note as a level at a gain of 0 dB.
fn chain(format: Format) -> Hosted {
    let mut plugin = Hosted::chain(
        &[&MIDI, &instrument::BUNDLE],
        format,
        Layout::None,
        &[Layout::None, Layout::Stereo],
    );
    levels(&mut plugin, 1);
    plugin
}

/// Sets the MIDI effect's `index`th parameter to `normalized`.
fn set_midi(plugin: &mut Hosted, index: usize, normalized: f64) {
    plugin.set(ProbeMidi::PARAMETERS[index].numeric_id(), normalized);
}

pub fn a_midi_effect_s_notes_play_the_instrument_after_it(format: Format) {
    let mut plugin = chain(format);
    let transpose = &ProbeMidi::PARAMETERS[TRANSPOSE.index()];
    set_midi(&mut plugin, TRANSPOSE.index(), transpose.normalized(12.0));
    let played = events(&[
        Event::note_on(10, 0, 60, 127),
        Event::note_off(600, 0, 60, 0),
    ]);
    let output = plugin.play_with(Play::new(2 * BLOCK).events(&played));
    let sent: Vec<(usize, [u8; 3])> = output.slot_events[0]
        .iter()
        .map(|event| (event.offset, event.data.to_midi().unwrap()))
        .collect();
    assert_eq!(sent, [(10, [0x90, 72, 127]), (600, [0x80, 72, 0])]);
    assert_levels(&output.channels, |frame| {
        if (10..600).contains(&frame) {
            level(72)
        } else {
            0.0
        }
    });
}

/// The chain of `chain`, the instrument also taking the chain's second event input as its own events, beside those the
/// MIDI effect sends, as a host that plays a track's own MIDI and an effect's into one instrument.
fn with_own_events(format: Format) -> Hosted {
    let mut plugin = chain(format);
    let mut config = plugin
        .chain
        .main_bus_config(
            SAMPLE_RATE,
            BLOCK,
            Layout::None,
            &[Layout::None, Layout::Stereo],
        )
        .expect(errors::PLUGIN_LOADS)
        .with_event_output_slots(vec![0])
        .with_event_inputs(2);
    let port = config.slots[1].events.inputs[0].port;
    config.slots[1].events.inputs.push(EventInputRoute::new(
        port,
        EventSource::External { port: 1 },
    ));
    plugin
        .chain
        .prepare_audio(&config)
        .expect(errors::PLUGIN_LOADS);
    plugin
}

/// A block's events for the MIDI effect: `pairs` notes started and ended at once, four at a frame, each of a key an
/// octave or more below MIDI's last, so that its echo is one, then `controllers` controller changes, which it passes
/// on as they are; and `own` controller changes for the instrument alone, on the chain's second event input. Each
/// controller change is of a controller of its own, to `value`, at the block's first frame: a VST3 host gives a
/// controller as the change of a parameter of its own, which reaches the plugin only as it changes, and plughost keeps
/// a parameter's value up to the frame before a change later in the block with a point of its own.
fn events_in(pairs: usize, controllers: usize, own: usize, value: u8) -> Events {
    let notes = (0..pairs).flat_map(|pair| {
        let key = (pair % 100) as u8;
        [
            Event::note_on(pair / 4, 0, key, 100),
            Event::note_off(pair / 4, 0, key, 0),
        ]
    });
    let controller = |index: usize| index as u8 + 1;
    let controllers =
        (0..controllers).map(move |index| Event::control_change(0, 0, controller(index), value));
    let own =
        (0..own).map(move |index| Event::control_change(0, 0, controller(index), value).on_port(1));
    let mut events: Events = notes.chain(controllers).chain(own).collect();
    events.sort_by_offset();
    events
}

/// The slot plughost's `error` names, if it names one.
fn slot_of(error: &plughost::Error) -> Option<usize> {
    match error {
        plughost::Error::Input { slot, .. }
        | plughost::Error::Operation { slot, .. }
        | plughost::Error::Crashed { slot, .. }
        | plughost::Error::TimedOut { slot, .. }
        | plughost::Error::Cancelled { slot, .. } => *slot,
        _ => None,
    }
}

/// Plays one block of `events` with `automation` points of the instrument's gain, the second slot's, at frame 0; the
/// events the MIDI effect sent, or the slot the error of the block names, if it names one.
fn block(plugin: &mut Hosted, events: &Events, automation: usize) -> Result<usize, Option<usize>> {
    let gain = instrument::parameter(GAIN);
    let changes: Vec<AutomationEvent> = (0..automation)
        .map(|_| {
            AutomationEvent::new(
                1,
                ParameterChange::new(u64::from(gain.numeric_id()), 0, gain.normalized(0.0)),
            )
        })
        .collect();
    let mut output = vec![vec![0.0; BLOCK]; 2];
    let mut out: Vec<&mut [f32]> = output.iter_mut().map(Vec::as_mut_slice).collect();
    let mut produced = Events::for_block();
    plugin
        .chain
        .process_audio_f32(
            &BlockContext::new(BLOCK),
            &[],
            &mut out,
            &changes,
            events,
            &mut produced,
        )
        .map_err(|error| slot_of(&error))?;
    Ok(plugin.chain.slot_events()[0].len())
}

/// A system exclusive message of `bytes` bytes, its start and its end among them.
fn sysex(bytes: usize) -> Vec<u8> {
    [0xF0]
        .into_iter()
        .chain(std::iter::repeat_n(0x7D, bytes - 2))
        .chain([0xF7])
        .collect()
}

/// The notes Echo doubles and the controllers the MIDI effect passes on that make `MAX_BLOCK_EVENTS - 1` events out
/// of it: `ECHOED` pairs and `PASSED` controllers.
const ECHOED: usize = MAX_BLOCK_EVENTS / 4 - 1;
const PASSED: usize = 3;

pub fn a_block_s_events_pass_the_chain_within_plughost_s_budget(format: Format) {
    let mut plugin = with_own_events(format);
    // As many events as a block holds, in, and so out.
    assert_eq!(
        block(&mut plugin, &events_in(MAX_BLOCK_EVENTS / 2, 0, 0, 1), 0),
        Ok(MAX_BLOCK_EVENTS)
    );
    // Echo sends each note twice: the MIDI effect's events, and the instrument's own, fill the instrument's block.
    set_midi(&mut plugin, ECHO.index(), 1.0);
    let out = MAX_BLOCK_EVENTS - 1;
    assert_eq!(
        block(&mut plugin, &events_in(ECHOED, PASSED, 1, 2), 0),
        Ok(out)
    );
    // So do they with an automation point of the instrument's in place of its own event.
    assert_eq!(
        block(&mut plugin, &events_in(ECHOED, PASSED, 0, 3), 1),
        Ok(out)
    );
    // As much system exclusive data as a block holds, most of it through the MIDI effect, the rest the instrument's
    // own.
    let message = sysex(4_096);
    let mut data: Events = (0..MAX_BLOCK_SYSEX_BYTES / message.len() - 1)
        .map(|index| Event::sysex(index, &message))
        .collect();
    data.push(Event::sysex(0, &message).on_port(1))
        .expect(errors::EVENTS_PLAYED);
    data.sort_by_offset();
    assert_eq!(
        block(&mut plugin, &data, 0),
        Ok(MAX_BLOCK_SYSEX_BYTES / message.len() - 1)
    );
    assert_eq!(
        plugin.chain.slot_events()[0].sysex_bytes(),
        MAX_BLOCK_SYSEX_BYTES - message.len()
    );
}

pub fn events_past_plughost_s_budget_in_the_second_slot_fail_the_block(format: Format) {
    let mut plugin = with_own_events(format);
    set_midi(&mut plugin, ECHO.index(), 1.0);
    // One event past the instrument's block, its own or an automation point, with the MIDI effect's: the block fails
    // in the second slot, though the chain's input holds half as many.
    assert_eq!(
        block(&mut plugin, &events_in(ECHOED, PASSED, 2, 4), 0),
        Err(Some(1))
    );
    // The chain refuses the next blocks until it is reset.
    assert!(block(&mut plugin, &Events::new(), 0).is_err());
    plugin.chain.reset().expect(errors::PLUGIN_RESETS);
    assert_eq!(
        block(&mut plugin, &events_in(ECHOED, PASSED, 0, 5), 1),
        Ok(MAX_BLOCK_EVENTS - 1)
    );
    assert_eq!(
        block(&mut plugin, &events_in(ECHOED, PASSED, 1, 6), 1),
        Err(Some(1))
    );
    plugin.chain.reset().expect(errors::PLUGIN_RESETS);
    // System exclusive data past a block's, the instrument's own message one byte longer: the chain's input holds it
    // all, so plughost refuses it there, naming no slot, before any slot processes it.
    let message = sysex(4_096);
    let mut data: Events = (0..MAX_BLOCK_SYSEX_BYTES / message.len() - 1)
        .map(|index| Event::sysex(index, &message))
        .collect();
    let longer = sysex(4_097);
    data.push(Event::sysex(0, &longer).on_port(1))
        .expect(errors::EVENTS_PLAYED);
    data.sort_by_offset();
    assert_eq!(block(&mut plugin, &data, 0), Err(None));
}
