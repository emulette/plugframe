//! egui widgets bound to one of the plugin's parameters, which reach the host as edits: a drag is one edit from `begin`
//! to `end`, and a click, a key, a turn of the wheel or typed text is an edit of its own. A slider shows the
//! parameter's name and its value as the host shows it, with its unit, moves along the parameter's taper, as the host's
//! control does, and takes typed text as the parameter reads it.
//!
//! A slider goes to the pointer as it is pressed and follows it. With Shift held, or ⌘, on Windows and Linux Ctrl, it
//! moves by a tenth of the pointer's movement from where it is, the pointer held in its place meanwhile
//! (`Frame::lock_pointer`), and goes on from there at full speed once the key is let go. A double-click sets the
//! parameter's default. A notch of the wheel over it moves it by a hundredth of its range, a thousandth with one of
//! those keys held, or by a step of a parameter that has steps or an interval, up and right being more; in a
//! `ScrollArea` the wheel scrolls the area instead. An editor that wants egui's own slider has `egui::Slider` with the
//! edits of `EditorContext`, and one that draws a knob has `Frame::drag` and `Frame::wheel`.
//!
//! `xy_pad` sets two parameters at once, moved as a slider is.
//!
//! A toggle's check box shows its name, and a choice's button its name and label. A read-only parameter's widget shows
//! the value, greyed out, and takes no input. `presets` is bound to the plugin's factory presets instead. Each
//! parameter's widget is told to the host as the parameter's control (`Frame::control`).
//!
//! Bound to no parameter, `LevelMeter` shows a level it is given, and `Keyboard` gives the notes played on it.

mod keyboard;
mod level_meter;
mod open_edits;
mod xy_pad;

use egui::{
    Button, Checkbox, Context, Id, PointerButton, PointerState, Rect, Response, Sense, Slider, Ui,
    Vec2, vec2,
};
use plugframe::{EditorContext, Param, Parameter, Preset};

use crate::frame::{self, Frame};
use crate::menu::Item;

pub use keyboard::{KeyPlayed, Keyboard, KeyboardResponse};
pub use level_meter::LevelMeter;
pub(crate) use open_edits::{DrawnEdit, OpenEdits, ending_edits};
pub use xy_pad::xy_pad;

/// The least share of a slider that a search for the next value goes on by, so that it ends soon.
const LEAST_KEY_STEP: f64 = 1.0 / 1_024.0;

/// The share of a parameter's range that a notch of the wheel moves it by, where it has no steps: from end to end in a
/// few turns of a wheel, which has some 24 notches to a turn.
const NOTCH: f64 = 0.01;

/// What parts of notches may miss of a whole one by their rounding.
const NOTCH_ROUNDING: f64 = 1e-4;

/// A slider for a continuous parameter.
pub fn slider<S: 'static>(ui: &mut Ui, frame: &Frame<'_, S>, param: Param<f64>) -> Response {
    controlling(frame, param, along_taper(ui, frame, param.index()))
}

/// A slider for a parameter of whole-number steps, which stops at each.
pub fn steps<S: 'static>(ui: &mut Ui, frame: &Frame<'_, S>, param: Param<i32>) -> Response {
    controlling(frame, param, along_taper(ui, frame, param.index()))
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

/// How a slider or a pad is held, which egui's memory keeps from a frame to the next.
#[derive(Clone, Copy)]
struct Grip {
    /// Where it was drawn.
    rect: Rect,
    /// An edit of its parameters is open.
    edits: bool,
    /// Where the drag has it, across and up from 0 to 1, once a fine movement took it off the pointer; not rounded to
    /// the parameters' values, so that slow movements add up.
    relative: Option<[f64; 2]>,
    /// How far the pointer moved in the drag, in points.
    travelled: f32,
    /// When a click on it was last released, by egui's time.
    clicked_at: f64,
    /// The parts of a notch the wheel moved by over a parameter with steps, across and up; a slider has the first.
    notches: [f64; 2],
}

impl Grip {
    /// The grip egui's memory has under `id`.
    fn of(egui: &Context, id: Id) -> Self {
        egui.data(|data| data.get_temp(id)).unwrap_or(Self {
            rect: Rect::NOTHING,
            edits: false,
            relative: None,
            travelled: 0.0,
            clicked_at: f64::NEG_INFINITY,
            notches: [0.0; 2],
        })
    }

    /// Follows a drag by the primary button in this frame, `started` in it or `stopped`: where it has the control, from
    /// `values`, the pointer going `size` points for the whole range across and up; none while the control goes to the
    /// pointer itself.
    fn follow<S: 'static>(
        &mut self,
        egui: &Context,
        frame: &Frame<'_, S>,
        [started, stopped]: [bool; 2],
        values: [f64; 2],
        size: Vec2,
    ) -> Option<[f64; 2]> {
        if started {
            self.travelled = 0.0;
            self.relative = None;
        }
        // What moved the pointer to the place of the press is no drag.
        let motion = if started {
            Vec2::ZERO
        } else {
            frame::motion(egui)
        };
        self.travelled += motion.length();
        let slowed = frame::slowed(egui);
        if slowed < 1.0 {
            self.relative.get_or_insert(values);
        }
        let [across, up] = self.relative.as_mut()?;
        let share = motion * slowed / size.max(Vec2::splat(1.0));
        *across = (*across + f64::from(share.x)).clamp(0.0, 1.0);
        *up = (*up - f64::from(share.y)).clamp(0.0, 1.0);
        if !stopped {
            frame.lock_pointer();
        }
        self.relative
    }

    /// Whether the release of the primary button in this frame ends a double-click, or a triple one, whose third would
    /// undo the second. egui counts the clicks of every button, and takes the press of a drag that held the pointer for
    /// one, as it goes by the pointer's place: each is to be a click on this alone.
    fn double_clicked(&mut self, egui: &Context) -> bool {
        let options = egui.options(|options| options.input_options);
        let (now, counted) = egui.input(|input| {
            let pointer = &input.pointer;
            let counted = pointer.button_double_clicked(PointerButton::Primary)
                || pointer.button_triple_clicked(PointerButton::Primary);
            (input.time, counted)
        });
        let clicked = self.travelled <= options.max_click_dist;
        let before = std::mem::replace(
            &mut self.clicked_at,
            if clicked { now } else { f64::NEG_INFINITY },
        );
        counted && clicked && now - before < options.max_double_click_delay
    }

    /// Keeps the grip under `id` for the next frame.
    fn keep(self, egui: &Context, id: Id) {
        egui.data_mut(|data| data.insert_temp(id, self));
    }
}

/// The part of the slider drawn at `slider` in the frame before that the pointer drags, or let go of in this frame, if
/// it is the rail, which is where the slider starts and not its number; with whether the drag starts in this frame, and
/// whether it stops.
fn dragged_rail(ui: &Ui, slider: Rect) -> Option<[bool; 2]> {
    let egui = ui.ctx();
    let dragged = egui.dragged_id();
    let part = egui.read_response(dragged.or_else(|| egui.drag_stopped_id())?)?;
    let starts = if ui.layout().prefer_right_to_left() {
        (part.rect.right() - slider.right()).abs()
    } else {
        (part.rect.left() - slider.left()).abs()
    };
    // Half a point for the rounding of the layout.
    let is_rail = slider.expand(0.5).contains_rect(part.rect) && starts < 0.5;
    is_rail.then(|| [egui.drag_started_id() == Some(part.id), dragged.is_none()])
}

/// A slider over the normalized value of the parameter at `index`, showing and reading its plain value's text; a
/// stepped parameter's stops at each step.
fn along_taper<S: 'static>(ui: &mut Ui, frame: &Frame<'_, S>, index: usize) -> Response {
    let context = frame.context();
    let Some(parameter) = context.parameter(index) else {
        return nothing(ui);
    };
    let egui = ui.ctx().clone();
    let id = ui.next_auto_id().with("plugframe.slider");
    let mut grip = Grip::of(&egui, id);
    let mut normalized = context.normalized(index);
    // egui moves a slider to the pointer whichever button is pressed on it.
    let moves = !ui.input(|input| only_another_button(&input.pointer));
    let rail = dragged_rail(ui, grip.rect).filter(|_| moves && !parameter.is_read_only());
    let relative = rail.and_then(|phase| {
        let travel = vec2(ui.spacing().slider_width, 1.0);
        grip.follow(&egui, frame, phase, [normalized, 0.0], travel)
    });
    if let Some([along, _]) = relative {
        normalized = parameter.normalized(parameter.plain(along));
    }
    let mut slider = Slider::from_get_set(0.0..=1.0, |moved| {
        if let Some(moved) = moved.filter(|_| moves && relative.is_none()) {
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
    let mut response = ui.add_enabled(!parameter.is_read_only(), slider);
    grip.rect = response.rect;
    if response.drag_started_by(PointerButton::Primary) {
        // A slider takes no focus as it is pressed, which a screen reader's focus then misses while it is dragged.
        response.request_focus();
        context.begin(index);
        grip.edits = true;
    }
    if grip.edits {
        if rail.is_some_and(|[_, stopped]| stopped) && grip.double_clicked(&egui) {
            normalized = parameter.default_normalized();
        }
        let before = context.normalized(index);
        if normalized != before {
            context.set_normalized(index, normalized);
        }
        if context.normalized(index) != before {
            response.mark_changed();
        }
        // Esc and another button end a drag too.
        if !response.dragged() {
            // Kept, the focus would keep the keyboard from the host, its transport's Space with it, until a click
            // elsewhere in the editor or Esc; Tab gives a slider the keyboard for its arrows.
            response.surrender_focus();
            context.end(index);
            grip.edits = false;
        }
        frame.drew_edit(DrawnEdit {
            id,
            indices: vec![index],
            is_open: grip.edits,
        });
    } else if response.changed() {
        let current = context.normalized(index);
        context.begin(index);
        context.set_normalized(index, off_its_value(parameter, current, normalized));
        context.end(index);
    }
    // A number being typed would come back over what the wheel sets.
    let typed = response.has_focus() && egui.text_edit_focused();
    if !parameter.is_read_only() && !grip.edits && !typed {
        let by = frame.notches(ui, &response);
        let turned = turned(
            parameter,
            context.normalized(index),
            f64::from(by.x + by.y),
            f64::from(frame::slowed(&egui)),
            &mut grip.notches[0],
        );
        if !response.hovered() {
            grip.notches = [0.0; 2];
        }
        if edit_if_new(context, index, turned) {
            response.mark_changed();
        }
    }
    grip.keep(&egui, id);
    response
}

/// Sets the parameter at `index` to `normalized` as an edit of its own, if that is another value than it has; whether
/// it is.
fn edit_if_new(context: &EditorContext, index: usize, normalized: f64) -> bool {
    let is_new = context.parameter(index).is_some_and(|parameter| {
        parameter.normalized(parameter.plain(normalized)) != context.normalized(index)
    });
    if is_new {
        context.begin(index);
        context.set_normalized(index, normalized);
        context.end(index);
    }
    is_new
}

/// Where `notches` of the wheel move `parameter` from `normalized`: a share of the range each, times `slowed`, or a
/// step or an interval for each whole one, `parts` keeping what is left of the others.
fn turned(
    parameter: &Parameter,
    normalized: f64,
    notches: f64,
    slowed: f64,
    parts: &mut f64,
) -> f64 {
    let steps = parameter.step_count();
    if steps == 0 && parameter.interval().is_none() {
        return (normalized + notches * NOTCH * slowed).clamp(0.0, 1.0);
    }
    *parts += notches;
    let whole = (*parts + NOTCH_ROUNDING.copysign(*parts)).trunc();
    if whole == 0.0 {
        return normalized;
    }
    *parts -= whole;
    let Some(interval) = parameter.interval() else {
        return (normalized + whole / f64::from(steps)).clamp(0.0, 1.0);
    };
    let (least, most) = parameter.bounds();
    let up = if parameter.is_reversed() {
        -whole
    } else {
        whole
    };
    // Counted from the least, whose own plain value may be −∞; the most need be no multiple.
    let at = ((parameter.plain(normalized).max(least) - least) / interval)
        .min((most - least) / interval);
    let to = if up > 0.0 {
        (at + NOTCH_ROUNDING).floor() + up
    } else {
        (at - NOTCH_ROUNDING).ceil() + up
    };
    parameter.normalized((least + to * interval).clamp(least, most))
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

    use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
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
                let frame = Frame::<()>::detached(context, vec2(400.0, 100.0));
                slider.set(along_taper(ui, &frame, 0).rect);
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

    /// Draws the widget tried; gives its response.
    type Draw = fn(&mut Ui, &Frame<'_, ()>) -> Response;

    /// A widget of the parameters of `context`, tried frame by frame.
    pub(super) struct Tried {
        egui: Context,
        pub(super) host: Rc<RecordingHost>,
        pub(super) context: EditorContext,
        draw: Draw,
        pub(super) modifiers: Modifiers,
        pub(super) rect: Rect,
        /// The width of a slider's rail.
        rail: f32,
        /// What the last frame told a screen reader of a change.
        pub(super) told: Vec<String>,
    }

    impl Tried {
        /// A slider of the first of `list`.
        fn new(list: &'static [Parameter]) -> Self {
            Self::of(list, |ui, frame| along_taper(ui, frame, 0))
        }

        pub(super) fn of(list: &'static [Parameter], draw: Draw) -> Self {
            let host = Rc::new(RecordingHost::default());
            let mut tried = Self {
                egui: Context::default(),
                context: EditorContext::new(
                    Arc::new(Parameters::new(list)),
                    Rc::clone(&host) as Rc<dyn HostEdits>,
                ),
                host,
                draw,
                modifiers: Modifiers::NONE,
                rect: Rect::NOTHING,
                rail: 0.0,
                told: Vec::new(),
            };
            tried.frame(Vec::new(), Vec2::ZERO);
            tried
        }

        /// Runs a frame with `events`, the wheel moved by `notches`; whether it asked to hold the pointer.
        pub(super) fn frame(&mut self, mut events: Vec<Event>, notches: Vec2) -> bool {
            events.insert(0, Event::ModifiersChanged(self.modifiers));
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 100.0))),
                events,
                ..RawInput::default()
            };
            let mut held = false;
            let mut output = self.egui.run_ui(input, |ui| {
                let frame =
                    Frame::<()>::detached(&self.context, vec2(400.0, 100.0)).with_wheel(notches);
                self.rail = ui.spacing().slider_width;
                self.rect = (self.draw)(ui, &frame).rect;
                held = frame.asked_pointer_lock();
            });
            self.told = output
                .platform_output
                .events
                .iter()
                .filter_map(|event| event.widget_info().label.clone())
                .collect();
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            held
        }

        /// The place `share` along the rail.
        fn on_rail(&self, share: f32) -> Pos2 {
            self.rect.left_center() + vec2(self.rail * share, 0.0)
        }

        pub(super) fn button(&mut self, pos: Pos2, pressed: bool) -> bool {
            let event = Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: self.modifiers,
            };
            self.frame(vec![event], Vec2::ZERO)
        }

        /// Moves the pointer to `pos`, then presses there.
        pub(super) fn press(&mut self, pos: Pos2) -> bool {
            self.frame(vec![Event::PointerMoved(pos)], Vec2::ZERO);
            self.button(pos, true)
        }

        /// Moves the mouse by `x` points across, the pointer held; whether the frame asked to hold it on.
        fn by(&mut self, x: f32) -> bool {
            self.frame(vec![Event::MouseMoved(vec2(x, 0.0))], Vec2::ZERO)
        }

        /// Turns the wheel by `notches` with the pointer on the rail.
        fn turn(&mut self, notches: Vec2) {
            let on = Event::PointerMoved(self.on_rail(0.5));
            self.frame(vec![on], notches);
        }

        fn value(&self) -> f64 {
            self.context.normalized(0usize)
        }
    }

    pub(super) fn is_near(value: f64, expected: f64) -> bool {
        (value - expected).abs() < 1e-5
    }

    #[test]
    fn a_double_click_on_the_rail_sets_the_default_within_its_second_edit() {
        let mut tried = Tried::new(&LIST);
        let place = tried.on_rail(0.2);
        for pressed in [true, false, true, false] {
            if pressed {
                tried.press(place);
            } else {
                tried.button(place, false);
            }
        }
        let clicked = match tried.host.take()[..] {
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, clicked),
                HostEdit::End(0),
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5),
                HostEdit::End(0),
            ] => clicked,
            ref edits => panic!("{edits:?}"),
        };
        assert!(clicked < 0.4);

        // On its number, right of the rail, it selects the text.
        let mut tried = Tried::new(&LIST);
        tried.context.edit(Param::<f64>::new(&LIST, 0), 20.0);
        tried.host.take();
        let number = tried.on_rail(1.0) + vec2(20.0, 0.0);
        for _ in 0..2 {
            tried.press(number);
            tried.button(number, false);
        }
        assert!(tried.egui.text_edit_focused());
        assert!(is_near(tried.value(), 0.2));
    }

    #[test]
    fn a_fine_drag_moves_from_the_value_by_a_tenth_and_stays_off_the_pointer() {
        for key in [Modifiers::SHIFT, Modifiers::COMMAND] {
            let mut tried = Tried::new(&LIST);
            tried.modifiers = key;
            assert!(tried.press(tried.on_rail(0.1)), "the pointer is held");
            assert_eq!(tried.value(), 0.5, "the press moves nothing");
            let quarter = tried.rail / 4.0;
            assert!(tried.by(quarter));
            assert!(is_near(tried.value(), 0.5 + 0.25 * 0.1));
            // The key let go, at full speed from there, up to the end and back from it.
            tried.modifiers = Modifiers::NONE;
            assert!(tried.by(quarter));
            assert!(is_near(tried.value(), 0.5 + 0.25 * 1.1));
            tried.by(quarter * 8.0);
            tried.by(-quarter);
            assert!(is_near(tried.value(), 0.75));
            assert!(!tried.button(tried.on_rail(0.1), false));
            assert!(is_near(tried.value(), 0.75), "the release moves nothing");
            let edits = tried.host.take();
            let ends = |edit: &&HostEdit| !matches!(edit, HostEdit::Perform(..));
            assert_eq!(
                edits.iter().filter(ends).collect::<Vec<_>>(),
                [&HostEdit::Begin(0), &HostEdit::End(0)]
            );
        }
    }

    #[test]
    fn a_fine_key_pressed_amid_a_drag_goes_on_from_the_value_there() {
        let mut tried = Tried::new(&LIST);
        assert!(
            !tried.press(tried.on_rail(0.2)),
            "a plain drag holds nothing"
        );
        let at = tried.value();
        assert!(at < 0.4);
        tried.modifiers = Modifiers::SHIFT;
        assert!(tried.by(tried.rail / 2.0));
        assert!(is_near(tried.value(), at + 0.05));
    }

    #[test]
    fn a_slow_fine_drag_adds_up_to_a_step_and_is_no_click() {
        const STEPS: [Parameter; 1] = [Parameter::new(
            "mode",
            "Mode",
            Range::Steps { min: 0, max: 4 },
            2.0,
        )];
        let mut tried = Tried::new(&STEPS);
        tried.modifiers = Modifiers::SHIFT;
        for _ in 0..2 {
            tried.press(tried.on_rail(0.5));
            // Past the half of a step.
            for _ in 0..15 {
                tried.by(tried.rail / 10.0);
            }
            tried.button(tried.on_rail(0.5), false);
        }
        assert_eq!(tried.value(), 1.0, "no double-click to the default");
    }

    #[test]
    fn a_drag_that_esc_ends_ends_its_edit() {
        let mut tried = Tried::new(&LIST);
        tried.press(tried.on_rail(0.2));
        let esc = Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        tried.frame(vec![esc], Vec2::ZERO);
        tried.button(tried.on_rail(0.2), false);
        let edits = tried.host.take();
        assert_eq!(edits.last(), Some(&HostEdit::End(0)));
        assert_eq!(edits.len(), 3);
    }

    #[test]
    fn a_notch_of_the_wheel_over_a_slider_is_an_edit_of_a_small_share_of_the_range() {
        let up = vec2(0.0, 1.0);
        let mut tried = Tried::new(&LIST);
        tried.turn(up);
        let notch = tried.value() - 0.5;
        assert!(notch > 0.0 && notch < 0.05);
        assert_eq!(
            tried.host.take(),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5 + notch),
                HostEdit::End(0)
            ]
        );
        tried.turn(vec2(-1.0, 0.0));
        assert!(is_near(tried.value(), 0.5), "to the left is less");
        tried.modifiers = Modifiers::SHIFT;
        tried.turn(up);
        assert!(is_near(tried.value(), 0.5 + notch / 10.0));

        // None beside it, nor while it is dragged.
        let at = tried.value();
        tried.frame(vec![Event::PointerMoved(pos2(399.0, 99.0))], up);
        assert_eq!(tried.value(), at);
        tried.press(tried.on_rail(0.5));
        tried.turn(up);
        assert_eq!(tried.value(), at);

        // In an area that scrolls, the wheel is the area's.
        let mut tried = Tried::of(&LIST, |ui, frame| {
            let area = egui::ScrollArea::vertical();
            area.show(ui, |ui| along_taper(ui, frame, 0)).inner
        });
        tried.frame(Vec::new(), Vec2::ZERO);
        tried.turn(up);
        assert_eq!(tried.host.take(), []);
    }

    #[test]
    fn a_notch_of_the_wheel_moves_a_parameter_of_steps_or_an_interval_by_one() {
        const STEPS: [Parameter; 1] = [Parameter::new(
            "mode",
            "Mode",
            Range::Steps { min: 0, max: 4 },
            2.0,
        )];
        const SPACED: [Parameter; 1] = [LIST[0].with_interval(6.0)];
        const REVERSED: [Parameter; 1] = [SPACED[0].reversed()];
        let half = vec2(0.0, 0.5);
        for (list, up, down) in [
            (&STEPS, 3.0, 2.0),
            (&SPACED, 54.0, 48.0),
            (&REVERSED, 42.0, 48.0),
        ] {
            let mut tried = Tried::new(list);
            if list[0].interval().is_some() {
                tried.context.set_plain(0usize, 48.0);
            }
            let plain = |tried: &Tried| list[0].plain(tried.value());
            let start = plain(&tried);
            tried.turn(half);
            assert_eq!(plain(&tried), start, "half a notch");
            // Forgotten as the pointer leaves.
            tried.frame(vec![Event::PointerMoved(pos2(399.0, 99.0))], Vec2::ZERO);
            tried.turn(half);
            assert_eq!(plain(&tried), start);
            tried.turn(half);
            assert_eq!(plain(&tried), up);
            tried.turn(-half * 2.0);
            assert_eq!(plain(&tried), down);
        }
        // The last interval, up to the most, is shorter.
        let turned = |plain, notches| {
            let at = turned(
                &SPACED[0],
                SPACED[0].normalized(plain),
                notches,
                1.0,
                &mut 0.0,
            );
            SPACED[0].plain(at)
        };
        assert_eq!(turned(96.0, 1.0), 100.0);
        assert_eq!(turned(100.0, -1.0), 96.0);
        assert_eq!(turned(0.0, -1.0), 0.0);
    }

    #[test]
    fn a_knob_of_the_editor_s_own_moves_as_a_slider_does() {
        let context = EditorContext::new(Arc::new(Parameters::new(&LIST)), Rc::new(NoHost));
        let egui = Context::default();
        // A frame of a knob: how far a drag and the wheel moved it, and whether it holds the pointer.
        let run = |mut events: Vec<Event>, modifiers| {
            events.insert(0, Event::ModifiersChanged(modifiers));
            let input = RawInput {
                events,
                ..RawInput::default()
            };
            let mut moved = (Vec2::ZERO, 0.0, false);
            let mut output = egui.run_ui(input, |ui| {
                let frame =
                    Frame::<()>::detached(&context, vec2(400.0, 100.0)).with_wheel(vec2(2.0, 1.0));
                let knob = ui.allocate_response(vec2(40.0, 40.0), Sense::drag());
                moved = (
                    frame.drag(&knob),
                    frame.wheel(ui, &knob),
                    frame.asked_pointer_lock(),
                );
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            moved
        };
        let pos = pos2(20.0, 20.0);
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let by = vec2(30.0, -20.0);
        run(Vec::new(), Modifiers::NONE);
        assert_eq!(
            run(vec![Event::PointerMoved(pos)], Modifiers::NONE),
            (Vec2::ZERO, 3.0, false)
        );
        let (_, fine, _) = run(Vec::new(), Modifiers::SHIFT);
        assert!(is_near(fine, 0.3));
        run(vec![button(true)], Modifiers::NONE);
        assert_eq!(
            run(vec![Event::MouseMoved(by)], Modifiers::NONE),
            (by, 0.0, true)
        );
        assert_eq!(
            run(vec![Event::MouseMoved(by)], Modifiers::SHIFT).0,
            by * 0.1
        );
        let released = vec![Event::MouseMoved(by), button(false)];
        assert_eq!(run(released, Modifiers::NONE), (by, 3.0, false));
    }
}
