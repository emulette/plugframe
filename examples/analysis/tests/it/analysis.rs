//! The plugin through each format, where hosts make it as an insert: the audio passes unchanged, and the editor, which
//! has no clips to list, opens.

use plugframe_test_host::errors;
use plugframe_test_host::{Bundle, Format, Plugin as Hosted};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Clips",
    clap_id: "dev.plugframe.example.analysis",
    au_unit: "aufx:PfAy:Pfrm",
};

/// Two blocks and a bit, so that the audio crosses a block's end.
const LENGTH: usize = 1_300;

pub fn the_audio_passes_unchanged(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let input: Vec<f32> = (0..LENGTH)
        .map(|frame| (frame as f32 * 0.05).sin() * 0.8)
        .collect();
    let output = plugin.play(&input);
    assert_eq!(output.len(), input.len());
    for (frame, (heard, played)) in output.iter().zip(&input).enumerate() {
        assert!(
            (heard - played).abs() < 1e-6,
            "frame {frame}: {heard} is not {played}"
        );
    }
}

pub fn the_editor_opens_and_closes(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin
        .chain
        .open_editor_without_focus(0)
        .expect(errors::EDITOR_OPENS);
    assert!(plugin.chain.editor_open(0).expect(errors::EDITOR_OPENS));
    plugin.chain.close_editor(0).expect(errors::EDITOR_OPENS);
    assert!(!plugin.chain.editor_open(0).expect(errors::EDITOR_OPENS));
}
