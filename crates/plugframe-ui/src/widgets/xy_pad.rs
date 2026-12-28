//! The pad of two parameters.

use egui::{
    EventFilter, Key, PointerButton, Rect, Response, Role, Sense, Stroke, StrokeKind, Tooltip, Ui,
    Vec2, WidgetInfo, lerp, pos2, remap_clamp, vec2,
};
use plugframe::{Param, Parameter};

use super::{DrawnEdit, Grip, NOTCH, nothing, off_its_value, text, turned};
use crate::frame::Frame;

/// The dot's radius, in points: as large as the handle of egui's slider at its usual size.
const DOT: f32 = 6.0;

/// A pad of `size` points that sets two continuous parameters at once, `x` to the right and `y` up, each along its
/// taper and in its own direction, as a slider does: a dot and two lines show where they are, and a tooltip their names
/// and values while the pointer is on it or drags it.
///
/// It is pressed and dragged as a slider is, finely too, and a double-click sets both defaults. The wheel moves `y`,
/// and `x` turned sideways or with Shift held, which is therefore no fine turn here; with the keyboard's focus the
/// arrows move each by a hundredth of its range. The host is told of both in one step (`EditorContext::together`), and
/// of the pad as the control of both (`Frame::control_of_several`).
///
/// A read-only parameter of the two shows where it is and does not move. The two are to be different ones: of the same
/// one twice, which a debug build panics for, `x` moves alone.
///
/// ```
/// use plugframe::Param;
/// use plugframe_ui::egui::{Ui, vec2};
/// use plugframe_ui::{Frame, widgets};
///
/// fn filter(ui: &mut Ui, frame: &Frame<'_, ()>, frequency: Param<f64>, resonance: Param<f64>) {
///     widgets::xy_pad(ui, frame, frequency, resonance, vec2(160.0, 120.0));
/// }
/// ```
pub fn xy_pad<S: 'static>(
    ui: &mut Ui,
    frame: &Frame<'_, S>,
    x: Param<f64>,
    y: Param<f64>,
    size: Vec2,
) -> Response {
    let context = frame.context();
    let indices = [x.index(), y.index()];
    let differ = indices[0] != indices[1];
    debug_assert!(differ, "the pad's two parameters are the same one");
    let (Some(across), Some(up)) = (context.parameter(x), context.parameter(y)) else {
        return nothing(ui);
    };
    let parameters: [&Parameter; 2] = [across, up];
    let moves = [!across.is_read_only(), !up.is_read_only() && differ];
    let takes_input = moves != [false; 2];
    let sense = if takes_input {
        Sense::drag()
    } else {
        Sense::hover()
    };
    let (rect, mut response) = ui.allocate_exact_size(size, sense);
    // The dot is whole at the ends too.
    let field = rect.shrink(DOT);
    let egui = ui.ctx().clone();
    let id = response.id.with("plugframe.pad");
    let mut grip = Grip::of(&egui, id);
    let values = indices.map(|index| context.normalized(index));

    let started = response.drag_started_by(PointerButton::Primary);
    if started {
        response.request_focus();
        grip.edits = true;
    }
    let dragged = grip.edits;
    let mut ends = false;
    let mut to = values;
    if dragged {
        let stopped = response.drag_stopped_by(PointerButton::Primary);
        if stopped || response.dragged_by(PointerButton::Primary) {
            let phase = [started, stopped];
            let relative = grip.follow(&egui, frame, phase, values, field.size());
            to = relative
                .or_else(|| {
                    let at = response.interact_pointer_pos()?;
                    let share = |at, range| f64::from(remap_clamp(at, range, 0.0..=1.0));
                    Some([
                        share(at.x, field.x_range().into()),
                        share(at.y, field.bottom()..=field.top()),
                    ])
                })
                .unwrap_or(values);
        }
        if stopped && grip.double_clicked(&egui) {
            to = parameters.map(Parameter::default_normalized);
        }
        // Esc and another button end a drag too.
        ends = !response.dragged();
        if ends {
            response.surrender_focus();
            grip.edits = false;
        }
    } else if takes_input {
        let steps = arrows(ui, &response);
        let notches = frame.notches(ui, &response);
        let notches = if ui.input(|input| input.modifiers.shift) {
            vec2(notches.x + notches.y, 0.0)
        } else {
            notches
        };
        for (axis, parameter) in parameters.into_iter().enumerate() {
            let by_keys = (values[axis] + f64::from(steps[axis]) * NOTCH).clamp(0.0, 1.0);
            let by_keys = off_its_value(parameter, values[axis], by_keys);
            let by_wheel = f64::from(notches[axis]);
            to[axis] = turned(parameter, by_keys, by_wheel, 1.0, &mut grip.notches[axis]);
        }
        if !response.hovered() {
            grip.notches = [0.0; 2];
        }
    }

    let is_new = [0, 1].map(|axis| {
        let parameter = parameters[axis];
        moves[axis] && parameter.normalized(parameter.plain(to[axis])) != values[axis]
    });
    if started || ends || is_new != [false; 2] {
        context.together(|context| {
            for axis in [0, 1].into_iter().filter(|&axis| moves[axis]) {
                let index = indices[axis];
                // A drag's edit is of both, whichever moves.
                if started || (!dragged && is_new[axis]) {
                    context.begin(index);
                }
                if is_new[axis] {
                    context.set_normalized(index, to[axis]);
                }
                if ends || (!dragged && is_new[axis]) {
                    context.end(index);
                }
            }
        });
    }
    if is_new != [false; 2] {
        response.mark_changed();
    }
    if dragged {
        let moving = [0, 1].into_iter().filter(|&axis| moves[axis]);
        frame.drew_edit(DrawnEdit {
            id,
            indices: moving.map(|axis| indices[axis]).collect(),
            is_open: !ends,
        });
    }
    grip.keep(&egui, id);

    let values = indices.map(|index| context.normalized(index));
    let texts = [0, 1].map(|axis| {
        let parameter = parameters[axis];
        format!(
            "{}: {}",
            parameter.name(),
            text(parameter, values[axis], context)
        )
    });
    response.widget_info(|| {
        WidgetInfo::labeled(
            Role::Slider,
            takes_input && ui.is_enabled(),
            texts.join(", "),
        )
    });
    draw(ui, &response, rect, field, values);
    if response.hovered() || response.dragged() {
        Tooltip::for_widget(&response).show(|ui| {
            for text in &texts {
                ui.label(text);
            }
        });
    }
    frame.control_of_several(&response, if differ { &indices } else { &indices[..1] });
    response
}

/// How far the arrow keys move the pad to the right and up while it has the keyboard's focus.
fn arrows(ui: &Ui, response: &Response) -> [f32; 2] {
    if !response.has_focus() {
        return [0.0; 2];
    }
    // An arrow otherwise moves the focus to the next widget.
    let taken = EventFilter {
        horizontal_arrows: true,
        vertical_arrows: true,
        ..EventFilter::default()
    };
    ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, taken));
    ui.input(|input| {
        let presses = |key| input.num_presses(key) as f32;
        [
            presses(Key::ArrowRight) - presses(Key::ArrowLeft),
            presses(Key::ArrowUp) - presses(Key::ArrowDown),
        ]
    })
}

/// Draws the pad at `rect`, its dot in `field` at `values`.
fn draw(ui: &Ui, response: &Response, rect: Rect, field: Rect, values: [f64; 2]) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let visuals = ui.visuals();
    let style = if response.sense.interactive() {
        ui.style().interact(response)
    } else {
        &visuals.widgets.noninteractive
    };
    let outline = if response.has_focus() {
        visuals.selection.stroke
    } else {
        visuals.widgets.noninteractive.bg_stroke
    };
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        style.corner_radius,
        visuals.extreme_bg_color,
        outline,
        StrokeKind::Inside,
    );
    let [across, up] = values.map(|value| value as f32);
    let dot = pos2(
        lerp(field.left()..=field.right(), across),
        lerp(field.bottom()..=field.top(), up),
    );
    let line = Stroke::new(1.0, style.bg_fill);
    painter.hline(rect.x_range(), dot.y, line);
    painter.vline(dot.x, rect.y_range(), line);
    painter.circle(dot, DOT, style.bg_fill, style.fg_stroke);
}

#[cfg(test)]
mod tests {
    use egui::{Event, Modifiers, Pos2};
    use plugframe::Range;
    use plugframe::testing::HostEdit::{Begin, End, FinishGroup, Perform, StartGroup};

    use super::super::tests::{Tried, is_near};
    use super::*;

    const RANGE: Range = Range::Linear {
        min: 0.0,
        max: 100.0,
    };
    const LIST: [Parameter; 2] = [
        Parameter::new("width", "Width", RANGE, 50.0),
        Parameter::new("depth", "Depth", RANGE, 25.0),
    ];

    fn pad() -> Tried {
        Tried::of(&LIST, |ui, frame| {
            let [x, y] = [0, 1].map(|index| Param::new(&LIST, index));
            xy_pad(ui, frame, x, y, vec2(120.0, 90.0))
        })
    }

    /// The place `across` and `up` along the pad's field.
    fn at(tried: &Tried, across: f32, up: f32) -> Pos2 {
        let field = tried.rect.shrink(DOT);
        field.left_bottom() + field.size() * vec2(across, -up)
    }

    fn values(tried: &Tried) -> [f64; 2] {
        [0usize, 1].map(|index| tried.context.normalized(index))
    }

    fn are_near(tried: &Tried, expected: [f64; 2]) -> bool {
        let values = values(tried);
        is_near(values[0], expected[0]) && is_near(values[1], expected[1])
    }

    #[test]
    fn a_drag_is_one_edit_of_both_told_together() {
        let mut tried = pad();
        tried.press(at(&tried, 0.75, 1.0));
        assert!(are_near(&tried, [0.75, 1.0]), "up is more");
        let [x, y] = values(&tried);
        assert_eq!(
            tried.host.take(),
            [
                StartGroup,
                Begin(0),
                Perform(0, x),
                Begin(1),
                Perform(1, y),
                FinishGroup
            ]
        );
        assert_eq!(tried.told.len(), 1);
        assert!(tried.told[0].contains("Width") && tried.told[0].contains("Depth"));

        // Past its edge, which it stays at.
        let away = at(&tried, -3.0, 0.5);
        tried.frame(vec![Event::PointerMoved(away)], Vec2::ZERO);
        assert!(are_near(&tried, [0.0, 0.5]));
        tried.host.take();
        tried.button(away, false);
        assert_eq!(tried.host.take(), [StartGroup, End(0), End(1), FinishGroup]);
    }

    #[test]
    fn a_double_click_sets_both_defaults_and_a_fine_drag_moves_both_by_a_tenth() {
        let mut tried = pad();
        let place = at(&tried, 0.9, 0.9);
        for _ in 0..2 {
            tried.press(place);
            tried.button(place, false);
        }
        assert!(are_near(&tried, [0.5, 0.25]));

        tried.modifiers = Modifiers::SHIFT;
        assert!(tried.press(place), "the pointer is held");
        let by = tried.rect.shrink(DOT).size() * vec2(0.5, -0.5);
        tried.frame(vec![Event::MouseMoved(by)], Vec2::ZERO);
        assert!(are_near(&tried, [0.55, 0.3]));
    }

    #[test]
    fn the_wheel_moves_y_and_turned_sideways_or_with_shift_x() {
        let mut tried = pad();
        let over = vec![Event::PointerMoved(at(&tried, 0.1, 0.1))];
        let up = vec2(0.0, 1.0);
        tried.frame(over.clone(), up);
        assert!(are_near(&tried, [0.5, 0.25 + NOTCH]));
        let edits = tried.host.take();
        let y = values(&tried)[1];
        assert_eq!(
            edits,
            [StartGroup, Begin(1), Perform(1, y), End(1), FinishGroup]
        );
        tried.frame(over.clone(), vec2(1.0, 0.0));
        tried.modifiers = Modifiers::SHIFT;
        tried.frame(over, up);
        assert!(are_near(&tried, [0.5 + 2.0 * NOTCH, 0.25 + NOTCH]));
    }

    #[test]
    fn the_arrows_move_it_while_it_has_the_focus() {
        let press = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let mut tried = pad();
        tried.frame(vec![press(Key::ArrowUp)], Vec2::ZERO);
        assert_eq!(values(&tried), [0.5, 0.25]);
        // Tab gives it the focus, and the frame after takes the arrows for it.
        tried.frame(vec![press(Key::Tab)], Vec2::ZERO);
        tried.frame(Vec::new(), Vec2::ZERO);
        for key in [Key::ArrowUp, Key::ArrowUp, Key::ArrowLeft] {
            tried.frame(vec![press(key)], Vec2::ZERO);
        }
        assert!(are_near(&tried, [0.5 - NOTCH, 0.25 + 2.0 * NOTCH]));
    }

    #[test]
    fn a_read_only_parameter_of_the_two_does_not_move() {
        const SHOWN: [Parameter; 2] = [LIST[0], LIST[1].read_only()];
        let mut tried = Tried::of(&SHOWN, |ui, frame| {
            let [x, y] = [0, 1].map(|index| Param::new(&SHOWN, index));
            xy_pad(ui, frame, x, y, vec2(120.0, 90.0))
        });
        let place = at(&tried, 0.75, 0.75);
        tried.press(place);
        tried.button(place, false);
        assert!(are_near(&tried, [0.75, 0.25]));
        let of_y = |edit: &_| matches!(edit, Begin(1) | Perform(1, _) | End(1));
        assert!(!tried.host.take().iter().any(of_y));
    }
}
