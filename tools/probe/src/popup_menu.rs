//! The editor's own menu, drawn with egui in popups outside the editor's window: the Menu button opens it as it is
//! pressed, under itself, or over itself where the screen has no room below; More opens its child beside its row. A
//! click on an item, or a release over one after pressing the button and dragging there, chooses it and closes them
//! all; Esc, a click outside them and the left arrow key in the child close them. The log has each key they take.

use plugframe_ui::Frame;
use plugframe_ui::egui::{self, Align, Layout, Response, Ui, Vec2, vec2};

use crate::editor::Shown;
use crate::{BYPASS, GAIN};

/// The menu's size and its child's, in points.
const ROOT: Vec2 = vec2(170.0, 130.0);
const MORE: Vec2 = vec2(150.0, 70.0);
/// The menu's items that set the gain, in dB.
const GAINS: [(&str, f64); 3] = [
    ("Gain -12 dB", -12.0),
    ("Gain -6 dB", -6.0),
    ("Gain 0 dB", 0.0),
];
/// The child's items, which set the bypass.
const BYPASSES: [(&str, bool); 2] = [("Bypass on", true), ("Bypass off", false)];

/// What the menu knows between frames.
#[derive(Default)]
pub(crate) struct Menu {
    /// The child is open.
    child: bool,
    /// The pointer was over More in the menu's last frame: the child opens as it moves onto More, so that the left
    /// arrow key closes it while the pointer stays there.
    over_more: bool,
    /// The item last chosen.
    pub(crate) chosen: Option<&'static str>,
}

/// The button that opens the menu, as it is pressed, so that a drag from it to an item and a release there choose it.
pub(crate) fn button(ui: &mut Ui, shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    let response = ui.button("Menu");
    if response.hovered() && ui.input(|input| input.pointer.primary_pressed()) {
        shown.menu.child = false;
        shown.menu.over_more = false;
        frame.open_popup(response.rect, ROOT, root);
    }
}

/// The menu: the gains, and More, which opens the child as the pointer is over it.
fn root(ui: &mut Ui, shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    log_keys(ui, "menu");
    egui::CentralPanel::default().show(ui, |ui| {
        ui.with_layout(Layout::top_down_justified(Align::LEFT), |ui| {
            for (label, db) in GAINS {
                let response = ui.selectable_label(false, label);
                if response.hovered() && shown.menu.child {
                    shown.menu.child = false;
                    frame.close_child_popup();
                }
                if chosen(ui, &response) {
                    frame.context().edit(GAIN, db);
                    choose(shown, frame, label);
                }
            }
            ui.separator();
            let more = ui.selectable_label(shown.menu.child, "More ▸");
            let entered = more.hovered() && !shown.menu.over_more;
            shown.menu.over_more = more.hovered();
            if entered && !shown.menu.child {
                shown.menu.child = true;
                frame.open_popup(more.rect, MORE, child);
            }
        });
    });
}

/// The child: the bypass's items; the left arrow key closes it.
fn child(ui: &mut Ui, shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    log_keys(ui, "menu's child");
    if ui.input(|input| input.key_pressed(egui::Key::ArrowLeft)) {
        shown.menu.child = false;
        frame.close_popup();
    }
    egui::CentralPanel::default().show(ui, |ui| {
        ui.with_layout(Layout::top_down_justified(Align::LEFT), |ui| {
            for (label, on) in BYPASSES {
                let response = ui.selectable_label(false, label);
                if chosen(ui, &response) {
                    frame.context().edit(BYPASS, on);
                    choose(shown, frame, label);
                }
            }
        });
    });
}

/// Whether the item of `response` is chosen: clicked, or the pointer pressed in the editor released over it.
fn chosen(ui: &Ui, response: &Response) -> bool {
    response.clicked() || (response.hovered() && ui.input(|input| input.pointer.primary_released()))
}

/// Notes `label` as chosen, and closes the menu.
fn choose(shown: &mut Shown, frame: &mut Frame<'_, Shown>, label: &'static str) {
    shown.menu.chosen = Some(label);
    log::info!("The popup menu's {label} was chosen");
    frame.close_popups();
}

/// Logs each key `popup` took in this frame.
fn log_keys(ui: &Ui, popup: &str) {
    ui.input(|input| {
        for event in &input.events {
            if let egui::Event::Key {
                key, pressed: true, ..
            } = event
            {
                log::info!("The {popup} took {key:?}");
            }
        }
    });
}
