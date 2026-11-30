//! The meter's editor: the level as a bar, the highest peak in dBFS with a button that clears it, and a slider for the
//! fall-off. Nothing asks it to draw at a fixed rate: it draws again when the worker has handed over a level or a peak
//! that differs from the one it drew last.

use std::sync::Arc;

use plugframe_ui::egui::{self, ProgressBar, Ui, Vec2, vec2};
use plugframe_ui::{EguiEditor, Frame, widgets};

use crate::FALLOFF;
use crate::levels::{Levels, Values};

/// The editor's size in points.
const SIZE: Vec2 = vec2(320.0, 140.0);
/// How far below 0 dBFS the bar's empty end is.
const RANGE_DB: f32 = 60.0;

/// What the editor shows.
pub struct Shown {
    levels: Arc<Levels>,
    /// The level and the highest peak as the last frame drew them.
    drawn: Values,
}

/// The editor, showing the `levels` the worker keeps.
pub fn editor(levels: Arc<Levels>) -> EguiEditor<Shown> {
    let drawn = levels.values();
    plugframe_ui::editor(SIZE, Shown { levels, drawn }, update)
        .redraw_when(|shown| shown.levels.values() != shown.drawn)
}

/// The editor's layout, drawn each frame.
fn update(ui: &mut Ui, shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    shown.drawn = shown.levels.values();
    let Values { level, highest } = shown.drawn;
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Meter");
        let bar = ProgressBar::new((level + RANGE_DB) / RANGE_DB);
        ui.add(bar.text(format!("{level:.1} dBFS")));
        ui.horizontal(|ui| {
            ui.label(format!("Highest peak {highest:.1} dBFS"));
            if ui.button("Clear").clicked() {
                shown.levels.clear_highest();
            }
        });
        widgets::slider(ui, frame, FALLOFF);
    });
}
