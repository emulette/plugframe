//! The MIDI effect probe before the instrument probe in a chain: what the MIDI effect sends, which the test reads from
//! its slot, plays the instrument; and the events a block holds, as plughost counts them in each slot.
//!
//! plughost takes a block of at most `MAX_BLOCK_EVENTS` events, automation points among them, and `MAX_BLOCK_SYSEX_BYTES`
//! of system exclusive data; from the second slot on, the events the slot before sent count with the slot's own events
//! and automation points, and a block past them in that slot fails, and the blocks after it until the chain is reset.
//! It is no part of plugframe's contract, whose block holds as many events either way: these tests judge the probes
//! within it.

use plugframe::Plugin;
use plugframe_probe_instrument::GAIN;
use plugframe_probe_midi::{ECHO, ProbeMidi, TRANSPOSE};

use plugframe_test_host::plughost::{
    AutomationEvent, BlockContext, Event, Events, Layout, MAX_BLOCK_EVENTS, MAX_BLOCK_SYSEX_BYTES,
    ParameterChange,
};
use plugframe_test_host::{BLOCK, Bundle, Format, Play, Plugin as Hosted};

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

/// A block's events for the MIDI effect: `pairs` notes started and ended at once, four at a frame, each of a key an
/// octave or more below MIDI's last, so that its echo is one.
fn notes(pairs: usize) -> Events {
    (0..pairs)
        .flat_map(|pair| {
            let key = (pair % 100) as u8;
            [
                Event::note_on(pair / 4, 0, key, 100),
                Event::note_off(pair / 4, 0, key, 0),
            ]
        })
        .collect()
}

/// Plays one block of `events` with `automation` of the instrument's gain, the second slot's, at frame 0; whether it
/// processed, and the events the MIDI effect sent.
fn block(plugin: &mut Hosted, events: &Events, automation: usize) -> Result<usize, ()> {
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
        .map_err(|_| ())?;
    Ok(plugin.chain.slot_events()[0].len())
}

pub fn a_block_s_events_pass_the_chain_within_plughost_s_budget(format: Format) {
    let mut plugin = chain(format);
    // As many events as a block holds, in, and so out.
    assert_eq!(
        block(&mut plugin, &notes(MAX_BLOCK_EVENTS / 2), 0),
        Ok(MAX_BLOCK_EVENTS)
    );
    // Echo sends each note twice: half the events in, with the second slot's automation, fill the second slot's.
    set_midi(&mut plugin, ECHO.index(), 1.0);
    assert_eq!(
        block(&mut plugin, &notes(MAX_BLOCK_EVENTS / 4 - 1), 4),
        Ok(MAX_BLOCK_EVENTS - 4)
    );
    // As much system exclusive data as a block holds, in, and so out.
    let message: Vec<u8> = [0xF0]
        .into_iter()
        .chain([0x7D; 4_094])
        .chain([0xF7])
        .collect();
    let sysex: Events = (0..MAX_BLOCK_SYSEX_BYTES / message.len())
        .map(|index| Event::sysex(index, &message))
        .collect();
    assert_eq!(
        block(&mut plugin, &sysex, 0),
        Ok(MAX_BLOCK_SYSEX_BYTES / message.len())
    );
    assert_eq!(
        plugin.chain.slot_events()[0].sysex_bytes(),
        MAX_BLOCK_SYSEX_BYTES
    );
}

pub fn events_past_plughost_s_budget_in_the_second_slot_fail_the_block(format: Format) {
    let mut plugin = chain(format);
    set_midi(&mut plugin, ECHO.index(), 1.0);
    // Half the events a block holds in, which Echo doubles, and one automation point of the second slot's.
    let notes = notes(MAX_BLOCK_EVENTS / 4);
    assert_eq!(block(&mut plugin, &notes, 1), Err(()));
    // The chain refuses the next blocks until it is reset.
    assert_eq!(block(&mut plugin, &Events::new(), 0), Err(()));
    plugin.chain.reset().expect("plughost resets the chain");
    assert_eq!(block(&mut plugin, &notes, 0), Ok(MAX_BLOCK_EVENTS));
}
