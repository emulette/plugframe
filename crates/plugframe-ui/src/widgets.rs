//! egui widgets bound to one of the plugin's parameters, which reach the host as edits: a drag is one edit from `begin`
//! to `end`, and a click, a key or typed text is an edit of its own. A slider shows the parameter's name and its value
//! as the host shows it, with its unit, moves along the parameter's taper, as the host's control does, and takes typed
//! text as the parameter reads it. A toggle's check box shows its name, and a choice's button its name and label.
//! `presets` is bound to the plugin's factory presets instead.

use egui::{Response, Sense, Slider, Ui, Vec2};
use plugframe::{EditorContext, Param, Parameter, Preset};

use crate::frame::Frame;
use crate::menu::Item;

/// A slider for a continuous parameter.
pub fn slider<S: 'static>(ui: &mut Ui, frame: &Frame<'_, S>, param: Param<f64>) -> Response {
    along_taper(ui, frame.context(), param.index())
}

/// A slider for a parameter of whole-number steps, which stops at each.
pub fn steps<S: 'static>(ui: &mut Ui, frame: &Frame<'_, S>, param: Param<i32>) -> Response {
    along_taper(ui, frame.context(), param.index())
}

/// A check box for a toggle, labelled with its name.
pub fn toggle<S: 'static>(ui: &mut Ui, frame: &Frame<'_, S>, param: Param<bool>) -> Response {
    let context = frame.context();
    let Some(parameter) = context.parameter(param) else {
        return nothing(ui);
    };
    let mut on = context.value(param);
    let response = ui.checkbox(&mut on, parameter.name());
    if response.changed() {
        context.edit(param, on);
    }
    response
}

/// A button showing a choice's name and label, which opens the system's menu of its labels, the current one checked.
pub fn choice<S: 'static>(ui: &mut Ui, frame: &mut Frame<'_, S>, param: Param<usize>) -> Response {
    let context = frame.context();
    let Some(parameter) = context.parameter(param) else {
        return nothing(ui);
    };
    let current = context.value(param);
    let response = ui.button(format!(
        "{}: {}",
        parameter.name(),
        parameter.text(current as f64)
    ));
    if response.clicked() {
        // The values a choice takes back as themselves: a slotted choice's slots left for later choices are none.
        let items = (0..=parameter.step_count() as usize)
            .filter(|&index| parameter.plain(parameter.normalized(index as f64)) == index as f64)
            .map(|index| Item::choice(parameter.text(index as f64), index == current, index))
            .collect();
        frame.menu(response.rect, items, move |chosen, _: &mut S, context| {
            context.edit(param, chosen)
        });
    }
    response
}

/// A button that opens the system's menu of `presets`, the plugin's `PRESETS`; the one chosen sets the parameters as
/// the user's edits.
pub fn presets<S: 'static>(
    ui: &mut Ui,
    frame: &mut Frame<'_, S>,
    presets: &'static [Preset],
) -> Response {
    let response = ui.button("Presets");
    if response.clicked() {
        let items = presets
            .iter()
            .map(|preset| Item::choice(preset.name(), false, preset))
            .collect();
        frame.menu(
            response.rect,
            items,
            |preset: &Preset, _: &mut S, context| {
                context.apply_preset(preset);
            },
        );
    }
    response
}

/// A slider over the normalized value of the parameter at `index`, showing and reading its plain value's text; a
/// stepped parameter's stops at each step.
fn along_taper(ui: &mut Ui, context: &EditorContext, index: usize) -> Response {
    let Some(parameter) = context.parameter(index) else {
        return nothing(ui);
    };
    let mut normalized = context.normalized(index);
    let mut slider = Slider::new(&mut normalized, 0.0..=1.0)
        .text(parameter.name())
        .custom_formatter(|normalized, _| text(parameter, normalized))
        .custom_parser(|text| {
            parameter
                .parse(text)
                .map(|plain| parameter.normalized(plain))
        });
    let steps = parameter.step_count();
    if steps > 0 {
        slider = slider.step_by(1.0 / f64::from(steps));
    }
    let response = ui.add(slider);
    if response.drag_started() {
        context.begin(index);
    }
    if response.changed() {
        if response.dragged() {
            context.set_normalized(index, normalized);
        } else {
            context.begin(index);
            context.set_normalized(index, normalized);
            context.end(index);
        }
    }
    if response.drag_stopped() {
        context.end(index);
    }
    response
}

/// The text of `normalized`'s plain value, with the unit.
fn text(parameter: &Parameter, normalized: f64) -> String {
    parameter.text_with_unit(parameter.plain(normalized))
}

/// No widget, for a handle the instance has no parameter at: one made from another plugin's parameters.
fn nothing(ui: &mut Ui) -> Response {
    ui.allocate_response(Vec2::ZERO, Sense::hover())
}
