//! egui widgets bound to one of the plugin's parameters, which reach the host as edits: a drag is one edit from `begin`
//! to `end`, and a click, a key or typed text is an edit of its own. A slider shows the parameter's name and its value
//! as the host shows it, with its unit, moves along the parameter's taper, as the host's control does, and takes typed
//! text as the parameter reads it. A toggle's check box shows its name, and a choice's button its name and label.
//! A read-only parameter's widget shows the value, greyed out, and takes no input.
//! `presets` is bound to the plugin's factory presets instead. Each parameter's widget is told to the host as the
//! parameter's control (`Frame::control`).

use egui::{Button, Checkbox, PointerButton, PointerState, Response, Sense, Slider, Ui, Vec2};
use plugframe::{EditorContext, Param, Parameter, Preset};

use crate::frame::Frame;
use crate::menu::Item;

/// The least share of a slider that a search for the next value goes on by, so that it ends soon.
const LEAST_KEY_STEP: f64 = 1.0 / 1_024.0;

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
    let response = ui.add_enabled(
        !parameter.is_read_only(),
        Checkbox::new(&mut on, parameter.name()),
    );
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
    let label = format!(
        "{}: {}",
        parameter.name(),
        parameter.text_in(current as f64, &context.values())
    );
    let response = ui.add_enabled(!parameter.is_read_only(), Button::new(label));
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
    // egui moves a slider to the pointer whichever button is pressed on it.
    let moves = !ui.input(|input| only_another_button(&input.pointer));
    let mut slider = Slider::from_get_set(0.0..=1.0, |moved| {
        if let Some(moved) = moved.filter(|_| moves) {
            normalized = moved;
        }
        normalized
    })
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
    let response = ui.add_enabled(!parameter.is_read_only(), slider);
    if response.drag_started_by(PointerButton::Primary) {
        // A slider takes no focus as it is pressed, which a screen reader's focus then misses while it is dragged.
        response.request_focus();
        context.begin(index);
    }
    if response.changed() {
        if response.dragged() {
            context.set_normalized(index, normalized);
        } else {
            let current = context.normalized(index);
            context.begin(index);
            context.set_normalized(index, off_its_value(parameter, current, normalized));
            context.end(index);
        }
    }
    if response.drag_stopped_by(PointerButton::Primary) {
        // Kept, the focus would keep the keyboard from the host, its transport's Space with it, until a click elsewhere
        // in the editor or Esc; Tab gives a slider the keyboard for its arrows.
        response.surrender_focus();
        context.end(index);
    }
    response
}

/// `moved`, or the nearest position past it that is another value than the one at `current`, where `moved` is rounded back
/// to that one: a key moves a slider by a point, which an interval wider than two would undo each time.
fn off_its_value(parameter: &Parameter, current: f64, moved: f64) -> f64 {
    if parameter.interval().is_none() || moved == current {
        return moved;
    }
    let value = parameter.plain(current);
    let by = moved - current;
    let by = by.signum() * by.abs().max(LEAST_KEY_STEP);
    let mut position = moved;
    while (0.0..=1.0).contains(&position) && parameter.plain(position) == value {
        position += by;
    }
    position.clamp(0.0, 1.0)
}

/// Whether a button of the pointer other than the primary one is held, or was until this frame, and the primary one is
/// not.
fn only_another_button(pointer: &PointerState) -> bool {
    let held = |button| pointer.button_down(button) || pointer.button_released(button);
    !held(PointerButton::Primary)
        && [
            PointerButton::Secondary,
            PointerButton::Middle,
            PointerButton::Extra1,
            PointerButton::Extra2,
        ]
        .into_iter()
        .any(held)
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
    use plugframe::testing::{HostEdit, RecordingHost};
    use plugframe::{HostEdits, NoHost, Parameters, Range};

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

    /// Presses `button` on the left end of the slider of `context`'s parameter in `egui`, or releases it, as `pressed` says
    /// in order.
    fn click(egui: &Context, context: &EditorContext, button: PointerButton, pressed: &[bool]) {
        let slider = Cell::new(Rect::NOTHING);
        let run = |events: Vec<Event>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 100.0))),
                events,
                ..RawInput::default()
            };
            let mut output = egui.run_ui(input, |ui| {
                slider.set(along_taper(ui, context, 0).rect);
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
        };
        run(Vec::new());
        let pos = slider.get().left_center() + vec2(4.0, 0.0);
        for &pressed in pressed {
            run(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
    }

    #[test]
    fn a_slider_holds_the_keyboard_while_pressed_and_gives_it_back_as_it_is_released() {
        let context = EditorContext::new(Arc::new(Parameters::new(&LIST)), Rc::new(NoHost));
        let egui = Context::default();
        click(&egui, &context, PointerButton::Primary, &[true]);
        assert!(
            egui.egui_wants_keyboard_input(),
            "the slider pressed has the keyboard"
        );
        click(&egui, &context, PointerButton::Primary, &[false]);
        assert!(
            !egui.egui_wants_keyboard_input(),
            "the slider released gave it back"
        );
    }

    #[test]
    fn a_slider_moves_to_the_primary_button_alone() {
        let host = Rc::new(RecordingHost::default());
        let context = EditorContext::new(
            Arc::new(Parameters::new(&LIST)),
            Rc::clone(&host) as Rc<dyn HostEdits>,
        );
        let egui = Context::default();
        click(&egui, &context, PointerButton::Secondary, &[true, false]);
        assert_eq!(host.take(), []);
        click(&egui, &context, PointerButton::Primary, &[true, false]);
        assert_eq!(host.take().first(), Some(&HostEdit::Begin(0)));
        assert!(context.normalized(0usize) < 0.5);
    }

    #[test]
    fn a_key_moves_a_slider_over_an_interval_wider_than_its_step() {
        const SPACED: Parameter = LIST[0].with_interval(6.0);
        for parameter in [SPACED, SPACED.reversed()] {
            let at = parameter.normalized(48.0);
            let up = off_its_value(&parameter, at, at + 0.004);
            let down = off_its_value(&parameter, at, at - 0.004);
            let sign = if parameter.is_reversed() { -1.0 } else { 1.0 };
            assert_eq!(parameter.plain(up), 48.0 + sign * 6.0);
            assert_eq!(parameter.plain(down), 48.0 - sign * 6.0);
        }
        assert_eq!(off_its_value(&LIST[0], 0.5, 0.504), 0.504);
        assert_eq!(off_its_value(&SPACED, 1.0, 1.0), 1.0);
    }

    #[test]
    fn a_read_only_parameter_s_slider_takes_no_edit() {
        const SHOWN: [Parameter; 1] = [LIST[0].read_only()];
        let host = Rc::new(RecordingHost::default());
        let context = EditorContext::new(
            Arc::new(Parameters::new(&SHOWN)),
            Rc::clone(&host) as Rc<dyn HostEdits>,
        );
        let egui = Context::default();
        click(&egui, &context, PointerButton::Primary, &[true, false]);
        assert_eq!(host.take(), []);
        assert!(!egui.egui_wants_keyboard_input());
    }
}
