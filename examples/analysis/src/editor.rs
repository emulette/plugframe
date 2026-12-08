//! The editor: whether the instance is the analysis AudioSuite plugin, and the clips of the last run with their
//! measurements, drawn again when a run changes them.

use std::sync::Arc;

use plugframe::Role;
use plugframe_ui::egui::{self, Ui, Vec2, vec2};
use plugframe_ui::{EguiEditor, Frame};

use crate::analysis::{Measurement, Results};

/// The editor's size in points.
const SIZE: Vec2 = vec2(380.0, 260.0);
/// What the editor says while no run has given it clips.
const NO_CLIPS: &str =
    "The analysis runs from Pro Tools' AudioSuite menu: select clips, then press Analyze.";

/// What the editor shows: the results the analysis keeps, and the clips as the last frame drew them.
pub struct Shown {
    results: Arc<Results>,
    drawn: Vec<Measurement>,
}

/// An editor that shows `results`, and draws again when a run changes them.
pub fn editor(results: Arc<Results>) -> EguiEditor<Shown> {
    let shown = Shown {
        results,
        drawn: Vec::new(),
    };
    plugframe_ui::editor(SIZE, shown, update)
        .redraw_when(|shown| shown.results.clips() != shown.drawn)
}

/// The editor's layout, drawn each frame.
fn update(ui: &mut Ui, shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    shown.drawn = shown.results.clips();
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Clips");
        // The instance's role, which the host gave before the editor opened.
        if frame.context().role() == Role::AudioSuite {
            ui.label("The analysis AudioSuite plugin: it measures the clips selected.");
        } else {
            ui.label("An insert: the audio passes unchanged.");
        }
        ui.separator();
        if shown.drawn.is_empty() {
            ui.label(NO_CLIPS);
        } else {
            table(ui, &shown.drawn);
        }
    });
}

/// The last run's clips, a row each, numbered in the order the host gave them.
fn table(ui: &mut Ui, clips: &[Measurement]) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        egui::Grid::new("clips").striped(true).show(ui, |ui| {
            for title in ["Clip", "Peak", "RMS", "Length"] {
                ui.strong(title);
            }
            ui.end_row();
            for (index, clip) in clips.iter().enumerate() {
                ui.label((index + 1).to_string());
                ui.label(format!("{:.1} dBFS", clip.peak_db));
                ui.label(format!("{:.1} dBFS", clip.rms_db));
                ui.label(format!("{:.2} s", clip.seconds));
                ui.end_row();
            }
        });
    });
}
