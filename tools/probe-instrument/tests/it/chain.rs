//! The MIDI effect probe before the instrument probe in a chain: what the MIDI effect sends, which the test reads from
//! its slot, plays the instrument.

use plugframe_test_host::plughost::{Event, Layout};
use plugframe_test_host::{BLOCK, Bundle, Format, Play, Plugin as Hosted, errors};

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

/// Transposes the MIDI effect's notes by `semitones`. The test reads its Transpose from the bundle instead of linking
/// the MIDI probe's crate, whose plugin entry points would clash with the instrument's in the test's executable.
fn transpose(plugin: &mut Hosted, semitones: i32) {
    let (info, _) = plugin
        .chain
        .parameters(0)
        .expect(errors::PLUGIN_LOADS)
        .into_iter()
        .find(|(info, _)| info.title == "Transpose")
        .expect(errors::PARAMETER_LISTED);
    let normalized = plugin
        .chain
        .parameter_from_text(0, info.id, &semitones.to_string())
        .expect(errors::PARAMETER_TEXT);
    plugin
        .chain
        .set_parameter(0, info.id, normalized)
        .expect(errors::PARAMETER_SETS);
}

pub fn a_midi_effect_s_notes_play_the_instrument_after_it(format: Format) {
    let mut plugin = chain(format);
    transpose(&mut plugin, 12);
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
