//! The saturator's editor: the factory presets, the button that saves the user's default and an A/B comparison above
//! the sliders, and the saturation's curve, which the view setting shows.

use plugframe::{EditorContext, Settings, units};
use plugframe_ui::egui::{self, CornerRadius, Sense, Shape, StrokeKind, Ui, Vec2, pos2, vec2};
use plugframe_ui::{EguiEditor, Frame, widgets};

use crate::{CURVE, DRIVE, FACTORY_PRESETS, MIX, OUTPUT, TONE, save_default};

/// The editor's size in points.
const SIZE: Vec2 = vec2(380.0, 410.0);
/// The names of the comparison's two slots.
const SLOTS: [&str; 2] = ["A", "B"];
/// The index of slot A.
const A: usize = 0;
/// The index of slot B.
const B: usize = 1;
/// What the editor says once the user's default is saved.
const SAVED: &str = "Saved as the default";
/// The side of the square the curve is drawn in, in points.
const CURVE_SIDE: f32 = 120.0;
/// How many segments the curve is drawn in.
const CURVE_SEGMENTS: u16 = 64;

/// What the editor keeps while its instance lives: the A/B comparison's slots and what the last save said.
#[derive(Default)]
pub struct Editing {
    /// The settings each slot holds while the other is in use; a slot not used yet holds none.
    slots: [Option<Settings>; 2],
    /// The slot in use, A at first.
    active: usize,
    /// What the last save of the user's default came to; empty before one.
    saved: String,
}

impl Editing {
    /// Makes `slot` the one in use: the current settings go into the slot left, and the settings the other holds, if
    /// it has any, are applied as the user's edits.
    fn switch_to(&mut self, slot: usize, context: &EditorContext) {
        self.slots[self.active] = Some(context.settings());
        if let Some(settings) = &self.slots[slot] {
            context.apply_settings(settings);
        }
        self.active = slot;
    }

    /// Gives slot B what slot A holds. While B is in use, that is applied as the user's edits.
    fn copy_a_to_b(&mut self, context: &EditorContext) {
        if self.active == A {
            self.slots[B] = Some(context.settings());
        } else if let Some(settings) = &self.slots[A] {
            context.apply_settings(settings);
        }
    }
}

/// The editor, opening with slot A in use.
pub fn editor() -> EguiEditor<Editing> {
    plugframe_ui::editor(SIZE, Editing::default(), update)
}

/// The editor's layout, drawn each frame.
fn update(ui: &mut Ui, editing: &mut Editing, frame: &mut Frame<'_, Editing>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Presets");
        ui.horizontal(|ui| {
            widgets::presets(ui, frame, &FACTORY_PRESETS);
            if ui.button("Save as default").clicked() {
                editing.saved = save(frame.context());
            }
            ui.label(editing.saved.as_str());
        });
        ui.horizontal(|ui| {
            ui.label("Compare");
            for (slot, name) in SLOTS.into_iter().enumerate() {
                if ui.selectable_label(editing.active == slot, name).clicked() {
                    editing.switch_to(slot, frame.context());
                }
            }
            if ui.button("Copy A to B").clicked() {
                editing.copy_a_to_b(frame.context());
            }
        });
        for param in [DRIVE, TONE, MIX, OUTPUT] {
            widgets::slider(ui, frame, param);
        }
        widgets::toggle(ui, frame, CURVE);
        if frame.context().value(CURVE) {
            draw_curve(ui, frame.context().value(DRIVE));
        }
    });
}

/// Keeps the settings now as the user's default, in the file of the plugin's folder; what that came to, to show.
fn save(context: &EditorContext) -> String {
    match save_default(&context.settings()) {
        Ok(()) => SAVED.to_owned(),
        Err(error) => format!("The default could not be saved: {error}"),
    }
}

/// The saturation's curve at `drive` dB: the output for each input from -1 to 1.
fn draw_curve(ui: &mut Ui, drive: f64) {
    let (response, painter) = ui.allocate_painter(vec2(CURVE_SIDE, CURVE_SIDE), Sense::hover());
    let rect = response.rect;
    let visuals = ui.visuals();
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        visuals.widgets.noninteractive.bg_stroke,
        StrokeKind::Inside,
    );
    let gain = units::db_to_gain(drive) as f32;
    let points = (0..=CURVE_SEGMENTS)
        .map(|segment| {
            let input = f32::from(segment) / f32::from(CURVE_SEGMENTS) * 2.0 - 1.0;
            let output = (input * gain).tanh();
            pos2(
                rect.center().x + input * rect.width() / 2.0,
                rect.center().y - output * rect.height() / 2.0,
            )
        })
        .collect();
    painter.add(Shape::line(points, visuals.selection.stroke));
}
