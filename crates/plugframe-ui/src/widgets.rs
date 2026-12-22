//! egui widgets bound to one of the plugin's parameters, which reach the host as edits: a drag is one edit from `begin`
//! to `end`, and a click, a key or typed text is an edit of its own. A slider shows the parameter's name and its value
//! as the host shows it, with its unit, moves along the parameter's taper, as the host's control does, and takes typed
//! text as the parameter reads it. A toggle's check box shows its name, and a choice's button its name and label.
//! `presets` is bound to the plugin's factory presets instead. Each parameter's widget is told to the host as the
//! parameter's control (`Frame::control`).

use egui::{Response, Sense, Slider, Ui, Vec2};
use plugframe::{EditorContext, Param, Parameter, Preset};

use crate::frame::Frame;
use crate::menu::Item;

/// A slider for a continuous parameter.
pub fn slider<S: 'static>(ui: &mut Ui, frame: &Frame<'_, S>, param: Param<f64>) -> Response {
    controlling(
        frame,
        param,
        along_taper(ui, frame.context(), param.index()),
    )
}

/// A slider for a parameter of whole-number steps, which stops at each.
pub fn steps<S: 'static>(ui: &mut Ui, frame: &Frame<'_, S>, param: Param<i32>) -> Response {
    controlling(
        frame,
        param,
        along_taper(ui, frame.context(), param.index()),
    )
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
    controlling(frame, param, response)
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
        parameter.text_in(current as f64, &context.values())
    ));
    if response.clicked() {
        let items = (0..parameter.choices().map_or(0, <[_]>::len))
            .map(|index| {
                Item::choice(
                    parameter.text_in(index as f64, &context.values()),
                    index == current,
                    index,
                )
            })
            .collect();
        frame.menu(response.rect, items, move |chosen, _: &mut S, context| {
            context.edit(param, chosen)
        });
    }
    controlling(frame, param, response)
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
        .custom_formatter(|normalized, _| text(parameter, normalized, context))
        .custom_parser(|text| {
            parameter
                .parse_in(text, &context.values())
                .map(|plain| parameter.normalized(plain))
        });
    let steps = parameter.step_count();
    if steps > 0 {
        slider = slider.step_by(1.0 / f64::from(steps));
    }
    let response = ui.add(slider);
    if response.drag_started() {
        // A slider takes no focus as it is pressed, which a screen reader's focus then misses while it is dragged.
        response.request_focus();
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
        // Kept, the focus would keep the keyboard from the host, its transport's Space with it, until a click elsewhere
        // in the editor or Esc; Tab gives a slider the keyboard for its arrows.
        response.surrender_focus();
        context.end(index);
    }
    response
}

/// `response`, told to the host as the control of the parameter `param`.
fn controlling<S: 'static>(
    frame: &Frame<'_, S>,
    param: impl Into<usize>,
    response: Response,
) -> Response {
    frame.control(&response, param);
    response
}

/// The text of `normalized`'s plain value, with the unit, reading the other parameters as they are now.
fn text(parameter: &Parameter, normalized: f64, context: &EditorContext) -> String {
    parameter.text_with_unit_in(parameter.plain(normalized), &context.values())
}

/// No widget, for a handle the instance has no parameter at: one made from another plugin's parameters.
fn nothing(ui: &mut Ui) -> Response {
    ui.allocate_response(Vec2::ZERO, Sense::hover())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;

    use egui::{Context, Event, Modifiers, PointerButton, RawInput, Rect, pos2, vec2};
    use plugframe::{NoHost, Parameters, Range};

    use super::*;

    const LIST: [Parameter; 1] = [Parameter::new(
        "mix",
        "Mix",
        Range::Linear {
            min: 0.0,
            max: 100.0,
        },
        50.0,
    )];

    #[test]
    fn a_slider_holds_the_keyboard_while_pressed_and_gives_it_back_as_it_is_released() {
        let context = EditorContext::new(Arc::new(Parameters::new(&LIST)), Rc::new(NoHost));
        let egui = Context::default();
        let slider = Cell::new(Rect::NOTHING);
        let run = |events: Vec<Event>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 100.0))),
                events,
                ..RawInput::default()
            };
            let mut output = egui.run_ui(input, |ui| {
                slider.set(along_taper(ui, &context, 0).rect);
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
        };
        let at = || slider.get().left_center() + vec2(4.0, 0.0);
        let press = |pressed| Event::PointerButton {
            pos: at(),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        run(Vec::new());
        run(vec![Event::PointerMoved(at()), press(true)]);
        assert!(
            egui.egui_wants_keyboard_input(),
            "the slider pressed has the keyboard"
        );
        run(vec![press(false)]);
        assert!(
            !egui.egui_wants_keyboard_input(),
            "the slider released gave it back"
        );
    }
}
