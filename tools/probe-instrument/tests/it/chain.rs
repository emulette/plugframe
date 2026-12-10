//! The MIDI effect probe before the instrument probe in a chain: what the MIDI effect sends, which the test reads from
//! its slot, plays the instrument.

use plugframe::Plugin;
use plugframe_probe_midi::{ProbeMidi, TRANSPOSE};

use plugframe_test_host::plughost::{Event, Layout};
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
