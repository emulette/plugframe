//! The instrument's editor: its Gain, a keyboard of two octaves, which plays the probe and shows the notes that sound,
//! the host's too, and their names.

use std::sync::Arc;

use plugframe::text;
use plugframe_ui::egui::{self, Ui, Vec2, vec2};
use plugframe_ui::widgets::{self, Keyboard};
use plugframe_ui::{EguiEditor, Frame};

use crate::GAIN;
use crate::keys::Keys;

/// The editor's size and the keyboard's, in points.
const SIZE: Vec2 = vec2(376.0, 180.0);
const KEYBOARD: Vec2 = vec2(360.0, 90.0);

/// What the editor shows.
pub(crate) struct Shown {
    keys: Arc<Keys>,
    /// The keys whose notes sounded as the last frame drew them.
    drawn: u128,
}

pub(crate) fn editor(keys: Arc<Keys>) -> EguiEditor<Shown> {
    plugframe_ui::editor(SIZE, Shown { keys, drawn: 0 }, update)
        .redraw_when(|shown| shown.keys.sounding() != shown.drawn)
}

fn update(ui: &mut Ui, shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    shown.drawn = shown.keys.sounding();
    let sounds = |key: u8| shown.drawn >> key & 1 == 1;
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Probe Instrument");
        widgets::slider(ui, frame, GAIN);
        // From C2 to C4.
        let keyboard = Keyboard::new(48..=72).with_size(KEYBOARD).show(ui, sounds);
        for played in keyboard.played {
            shown.keys.play(played);
        }
        let names: Vec<_> = (0..=127)
            .filter(|&key| sounds(key))
            .map(|key| text::note(f64::from(key)))
            .collect();
        ui.label(format!("Sounding: {}", names.join(" ")));
    });
}
