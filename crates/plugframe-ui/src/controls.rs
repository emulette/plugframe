//! Where the editor's last frame drew the controls of the plugin's parameters, for a host that asks which parameter is at
//! a place, for its menu of the one clicked, and for the presses it takes before the editor.

use std::cell::{Cell, RefCell};

use egui::{Context, Id, LayerId, PointerButton, Popup, Pos2, Rect};
use plugframe::{EditorContext, MousePhase};

/// The parameters a control sets, by their indices: one, or several at once, as an XY pad's two.
#[derive(Debug, Clone)]
pub(crate) struct Sets {
    /// The one a host that asks for one gets.
    pub(crate) first: usize,
    /// The others; empty for one alone, which allocates nothing.
    pub(crate) others: Box<[usize]>,
}

impl Sets {
    /// Offers the host of `context` the mouse on the control; whether it took it.
    fn offer(&self, context: &EditorContext, phase: MousePhase, button: PointerButton) -> bool {
        let secondary = button == PointerButton::Secondary;
        if self.others.is_empty() {
            return context.offer_mouse(self.first, phase, secondary);
        }
        let all: Vec<usize> = std::iter::once(self.first)
            .chain(self.others.iter().copied())
            .collect();
        context.offer_mouse_on_several(&all, phase, secondary)
    }
}

/// A parameter's control as a frame drew it, or one of several parameters.
#[derive(Debug, Clone)]
pub(crate) struct Control {
    /// Where it is, in points, as much of it as shows.
    pub(crate) rect: Rect,
    pub(crate) layer: LayerId,
    pub(crate) sets: Sets,
}

/// Where the pass of `egui` that ends has a click of the secondary button, or what stands for it on a touchscreen, a
/// finger held still, in points.
pub(crate) fn secondary_click(egui: &Context) -> Option<Pos2> {
    let held = finger_held(egui);
    egui.input(|input| {
        (held || input.pointer.secondary_clicked())
            .then(|| input.pointer.interact_pos())
            .flatten()
    })
}

/// Whether the pass of `egui` that ends is the one in which a finger has been held still for as long as egui takes one
/// for a secondary click. egui says so itself only of the widgets that take clicks, and a slider takes drags alone.
fn finger_held(egui: &Context) -> bool {
    let options = egui.options(|options| options.input_options);
    let ended = egui.input(|input| {
        let pointer = &input.pointer;
        // The press can become a click no more, as the finger moved or as long as it is held.
        if !(input.any_touches() && pointer.primary_down() && pointer.is_decidedly_dragging()) {
            return None;
        }
        let press = pointer.press_start_time()?;
        let moved = pointer.press_origin()?.distance(pointer.interact_pos()?);
        let still = moved <= options.max_click_dist;
        Some((
            press,
            still && input.time - press > options.max_click_duration,
        ))
    });
    let Some((press, held)) = ended else {
        return false;
    };
    // Judged once for each press: a finger that moved away and came back was not held.
    let id = Id::unique("plugframe.finger_held");
    let judged = egui.data_mut(|data| {
        let judged = data.get_temp::<f64>(id);
        data.insert_temp(id, press);
        judged
    });
    held && judged != Some(press)
}

/// A press on a control that the host took, until its release: what the control sets and the button. It is not borrowed
/// over a call to the host, which may run its own loop in one.
#[derive(Default)]
pub(crate) struct HostPress(RefCell<Option<(Sets, PointerButton)>>);

impl HostPress {
    /// Offers the host of `context` a press of `button` on the control that `sets` its parameters; whether it took it.
    pub(crate) fn press(
        &self,
        context: &EditorContext,
        sets: Option<Sets>,
        button: PointerButton,
    ) -> bool {
        // One whose release never came, as a host's menu may keep it, is over.
        self.0.replace(None);
        // A host has no use for the other buttons.
        let the_host_s = matches!(button, PointerButton::Primary | PointerButton::Secondary);
        let Some(sets) = sets.filter(|_| the_host_s) else {
            return false;
        };
        let took = sets.offer(context, MousePhase::Press, button);
        if took {
            self.0.replace(Some((sets, button)));
        }
        took
    }

    /// Whether the host took a press whose release did not come yet.
    pub(crate) fn is_held(&self) -> bool {
        self.0.borrow().is_some()
    }

    /// Tells the host the mouse moved during a press it took.
    pub(crate) fn moved(&self, context: &EditorContext) {
        let press = self.0.borrow().clone();
        if let Some((sets, button)) = press {
            sets.offer(context, MousePhase::Drag, button);
        }
    }

    /// Tells the host `button` was released, if it took its press; whether it did.
    pub(crate) fn release(&self, context: &EditorContext, button: PointerButton) -> bool {
        let press = self.0.borrow_mut().take_if(|(_, held)| *held == button);
        let Some((sets, _)) = press else {
            return false;
        };
        sets.offer(context, MousePhase::Release, button);
        true
    }
}

/// Which parameter's control the host was last told the pointer is on, which the window and the open editor the host
/// holds share.
#[derive(Default)]
pub(crate) struct Hover {
    told: Cell<Option<usize>>,
    /// The buttons held, a bit each: the pointer is the control's it was pressed on until their release.
    held: Cell<u8>,
    /// The editor closes: the host is told nothing more.
    closed: Cell<bool>,
}

impl Hover {
    /// The pointer is on the control of the parameter at `index`, or on none: the host of `context` is told if that
    /// changed, unless a button is held.
    pub(crate) fn follow(&self, context: &EditorContext, index: Option<usize>) {
        if self.held.get() == 0 && !self.closed.get() && self.told.replace(index) != index {
            context.hover(index);
        }
    }

    pub(crate) fn press(&self, button: PointerButton) {
        self.held.set(self.held.get() | 1 << button as u8);
    }

    pub(crate) fn release(&self, button: PointerButton) {
        self.held.set(self.held.get() & !(1 << button as u8));
    }

    /// No button is held, as where the host kept the release of a press it took.
    pub(crate) fn release_all(&self) {
        self.held.set(0);
    }

    /// The editor closes, with the pointer on none of its controls.
    pub(crate) fn close(&self, context: &EditorContext) {
        self.release_all();
        self.follow(context, None);
        self.closed.set(true);
    }
}

/// The controls of the editor's last frame, which the window and the open editor the host holds share.
#[derive(Default)]
pub(crate) struct Controls {
    /// In the order drawn.
    drawn: RefCell<Vec<Control>>,
    /// The egui that drew them; none before the first frame.
    egui: RefCell<Option<Context>>,
}

impl Controls {
    /// Takes `drawn`, the controls of the frame `egui` drew, in place of those of the frame before.
    pub(crate) fn follow(&self, egui: &Context, drawn: Vec<Control>) {
        *self.drawn.borrow_mut() = drawn;
        self.egui.borrow_mut().get_or_insert_with(|| egui.clone());
    }

    /// The index of the parameter whose control is at `at`, in points, the first of a control of several.
    pub(crate) fn at(&self, at: Pos2) -> Option<usize> {
        self.sets_at(at).map(|sets| sets.first)
    }

    /// What the control at `at`, in points, sets: the last drawn there, unless something else, as a menu drawn with
    /// egui, is over it.
    pub(crate) fn sets_at(&self, at: Pos2) -> Option<Sets> {
        let egui = self.egui.borrow();
        let top = egui
            .as_ref()?
            .layer_id_at(at)
            .unwrap_or_else(LayerId::background);
        self.drawn
            .borrow()
            .iter()
            .rev()
            .find(|control| control.layer == top && control.rect.contains(at))
            .map(|control| control.sets.clone())
    }

    /// The host's menu a click of the secondary button at `at`, in points, opens: the parameter whose control is there, by
    /// its index, and where in logical pixels; none while a menu or a popup drawn with egui is open, as one the click
    /// opened.
    pub(crate) fn menu_at(&self, at: Pos2) -> Option<(usize, Pos2)> {
        let index = self.at(at)?;
        let egui = self.egui.borrow();
        let egui = egui.as_ref()?;
        (!Popup::is_any_open(egui)).then(|| (index, (at.to_vec2() * egui.zoom_factor()).to_pos2()))
    }

    /// The index of the parameter whose control is `x` and `y` logical pixels from the editor's top left corner.
    pub(crate) fn at_logical(&self, x: f64, y: f64) -> Option<usize> {
        let zoom = self.egui.borrow().as_ref()?.zoom_factor();
        self.at(Pos2::new(x as f32 / zoom, y as f32 / zoom))
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use egui::{
        Area, Event, Modifiers, Order, RawInput, Sense, TouchDeviceId, TouchId, TouchPhase, pos2,
        vec2,
    };
    use plugframe::testing::{HostEdit, RecordingHost};
    use plugframe::{HostEdits, NoHost, Param, Parameter, Parameters, Range};

    use super::*;
    use crate::Frame;
    use crate::widgets;

    const LIST: [Parameter; 3] = [
        Parameter::new("gain", "Gain", Range::Linear { min: 0.0, max: 1.0 }, 0.5),
        Parameter::new("mute", "Mute", Range::Toggle, 0.0),
        Parameter::new("page", "Page", Range::Toggle, 0.0).hidden(),
    ];
    const GAIN: Param<f64> = Param::new(&LIST, 0);
    const MUTE: Param<bool> = Param::new(&LIST, 1);

    #[test]
    fn a_place_has_the_parameter_whose_control_shows_there() {
        let context = EditorContext::new(Arc::new(Parameters::new(&LIST)), Rc::new(NoHost));
        let egui = Context::default();
        egui.options_mut(|options| options.zoom_factor = 2.0);
        let controls = Controls::default();
        let mut places = [Rect::NOTHING; 2];
        let mut covered = false;
        // A second frame, as an area takes its place in the one after it first shows.
        for cover in [false, true, true] {
            let mut drawn = Vec::new();
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                ..RawInput::default()
            };
            let mut output = egui.run_ui(input, |ui| {
                let frame = Frame::<()>::detached(&context, vec2(800.0, 400.0));
                places = [
                    widgets::slider(ui, &frame, GAIN).rect,
                    widgets::toggle(ui, &frame, MUTE).rect,
                ];
                if cover {
                    Area::new(Id::unique("menu"))
                        .order(Order::Foreground)
                        .fixed_pos(places[1].min)
                        .show(ui.ctx(), |ui| ui.allocate_space(places[1].size()));
                }
                drawn = frame.finish().controls;
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            controls.follow(&egui, drawn);
            let at = |place: Rect| {
                let center = place.center().to_vec2() * 2.0;
                controls.at_logical(f64::from(center.x), f64::from(center.y))
            };
            assert_eq!(at(places[0]), Some(0));
            covered = at(places[1]).is_none();
            if !cover {
                assert_eq!(at(places[1]), Some(1));
            }
        }
        assert!(covered, "an area over the control hides it");
        assert_eq!(controls.at(pos2(399.0, 199.0)), None);
    }

    #[test]
    fn a_secondary_click_on_a_control_opens_the_host_s_menu_unless_the_editor_opens_its_own() {
        let context = EditorContext::new(Arc::new(Parameters::new(&LIST)), Rc::new(NoHost));
        let egui = Context::default();
        egui.options_mut(|options| options.zoom_factor = 2.0);
        let controls = Controls::default();
        let mut places = [Rect::NOTHING; 2];
        // A frame of the gain's control, and the mute's, which has a menu of its own; the menu of the host's it opens.
        let mut run = |events: Vec<Event>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                events,
                ..RawInput::default()
            };
            let (mut drawn, mut clicked) = (Vec::new(), None);
            let mut output = egui.run_ui(input, |ui| {
                let frame = Frame::<()>::detached(&context, vec2(800.0, 400.0));
                let gain = widgets::slider(ui, &frame, GAIN);
                let mute = widgets::toggle(ui, &frame, MUTE);
                mute.context_menu(|ui| {
                    ui.label("The editor's own");
                });
                places = [gain.rect, mute.rect];
                drawn = frame.finish().controls;
                clicked = secondary_click(ui.ctx()).or(clicked);
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            controls.follow(&egui, drawn);
            (places, clicked.and_then(|at| controls.menu_at(at)))
        };
        let (places, _) = run(Vec::new());
        let mut click = |pos: Pos2, button: PointerButton| {
            let at = |pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            };
            run(vec![Event::PointerMoved(pos), at(true)]);
            run(vec![at(false)]).1
        };
        let gain = places[0].center();
        assert_eq!(click(gain, PointerButton::Primary), None);
        assert_eq!(
            click(gain, PointerButton::Secondary),
            Some((0, (gain.to_vec2() * 2.0).to_pos2()))
        );
        assert_eq!(click(places[1].center(), PointerButton::Secondary), None);
    }

    #[test]
    fn a_finger_held_still_on_a_control_opens_the_host_s_menu_once() {
        let context = EditorContext::new(Arc::new(Parameters::new(&LIST)), Rc::new(NoHost));
        let egui = Context::default();
        let mut place = Rect::NOTHING;
        // A frame at `time` of the gain's control; where it has a secondary click.
        let mut run = |time: f64, events: Vec<Event>| {
            let input = RawInput {
                time: Some(time),
                events,
                ..RawInput::default()
            };
            let mut clicked = None;
            let mut output = egui.run_ui(input, |ui| {
                let frame = Frame::<()>::detached(&context, vec2(800.0, 400.0));
                place = widgets::slider(ui, &frame, GAIN).rect;
                clicked = secondary_click(ui.ctx()).or(clicked);
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            (place.center(), clicked)
        };
        let (gain, _) = run(0.0, Vec::new());
        let finger = |phase, pos| Event::Touch {
            device_id: TouchDeviceId(0),
            id: TouchId(1),
            phase,
            pos,
            force: None,
        };
        let pointer = |pressed| Event::PointerButton {
            pos: gain,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let land = || {
            vec![
                finger(TouchPhase::Start, gain),
                Event::PointerMoved(gain),
                pointer(true),
            ]
        };
        let lift = || vec![finger(TouchPhase::End, gain), pointer(false)];

        let held = [10.0, 10.5, 12.0, 12.1].map(|time| {
            let events = if time == 10.0 { land() } else { Vec::new() };
            run(time, events).1
        });
        assert_eq!(held, [None, None, Some(gain), None]);
        assert_eq!(run(12.2, lift()).1, None);

        let away = gain + vec2(40.0, 0.0);
        let moved = [
            (20.0, land()),
            (20.1, vec![Event::PointerMoved(away)]),
            (20.2, vec![Event::PointerMoved(gain)]),
            (22.0, Vec::new()),
        ]
        .map(|(time, events)| run(time, events).1);
        assert_eq!(moved, [None; 4], "a drag that came back");
    }

    #[test]
    fn the_host_is_told_the_control_under_the_pointer_as_it_changes_and_not_while_a_button_is_held()
    {
        let host = Rc::new(RecordingHost::default());
        let context = EditorContext::new(
            Arc::new(Parameters::new(&LIST)),
            Rc::clone(&host) as Rc<dyn HostEdits>,
        );
        let hover = Hover::default();
        for index in [None, Some(0), Some(0), Some(1)] {
            hover.follow(&context, index);
        }
        assert_eq!(
            host.take(),
            [HostEdit::Hovered(Some(0)), HostEdit::Hovered(Some(1))]
        );
        hover.press(PointerButton::Primary);
        hover.press(PointerButton::Secondary);
        hover.follow(&context, None);
        hover.release(PointerButton::Primary);
        hover.follow(&context, Some(0));
        assert_eq!(host.take(), []);
        hover.release(PointerButton::Secondary);
        hover.follow(&context, Some(0));
        assert_eq!(host.take(), [HostEdit::Hovered(Some(0))]);

        hover.press(PointerButton::Primary);
        hover.close(&context);
        hover.follow(&context, Some(1));
        assert_eq!(host.take(), [HostEdit::Hovered(None)]);
    }

    /// A host that takes the presses of the secondary button, keeping what it was offered.
    #[derive(Default)]
    struct Taking(RefCell<Vec<(Vec<usize>, MousePhase, bool)>>);

    impl HostEdits for Taking {
        fn begin(&self, _index: usize) {}

        fn perform(&self, _index: usize, _normalized: f64) {}

        fn end(&self, _index: usize) {}

        fn resize(&self, _width: f64, _height: f64) -> bool {
            false
        }

        fn mouse(&self, index: usize, phase: MousePhase, secondary: bool) -> bool {
            self.mouse_on_several(&[index], phase, secondary)
        }

        fn mouse_on_several(&self, indices: &[usize], phase: MousePhase, secondary: bool) -> bool {
            self.0
                .borrow_mut()
                .push((indices.to_vec(), phase, secondary));
            phase == MousePhase::Press && secondary
        }
    }

    #[test]
    fn a_press_the_host_takes_is_the_host_s_until_its_release() {
        use MousePhase::{Drag, Press, Release};
        let host = Rc::new(Taking::default());
        let context = EditorContext::new(
            Arc::new(Parameters::new(&LIST)),
            Rc::clone(&host) as Rc<dyn HostEdits>,
        );
        let press = HostPress::default();
        let mute = || {
            Some(Sets {
                first: 1,
                others: Box::default(),
            })
        };
        assert!(!press.press(&context, None, PointerButton::Secondary));
        assert!(!press.press(&context, mute(), PointerButton::Middle));
        assert_eq!(host.0.take(), []);

        assert!(!press.press(&context, mute(), PointerButton::Primary));
        press.moved(&context);
        assert!(!press.release(&context, PointerButton::Primary));
        assert_eq!(host.0.take(), [(vec![1], Press, false)]);

        assert!(press.press(&context, mute(), PointerButton::Secondary));
        press.moved(&context);
        assert!(!press.release(&context, PointerButton::Primary));
        assert!(press.release(&context, PointerButton::Secondary));
        assert!(!press.release(&context, PointerButton::Secondary));
        assert_eq!(
            host.0.take(),
            [Press, Drag, Release].map(|phase| (vec![1], phase, true))
        );
    }

    #[test]
    fn a_host_is_offered_the_mouse_on_every_parameter_it_sets_of_a_control_of_several() {
        let host = Rc::new(Taking::default());
        let context = EditorContext::new(
            Arc::new(Parameters::new(&LIST)),
            Rc::clone(&host) as Rc<dyn HostEdits>,
        );
        let egui = Context::default();
        let controls = Controls::default();
        // The controls' places, and what each sets, the page being none of the host's.
        let several: [&[usize]; 3] = [&[2, 1, 0], &[2, 0], &[2]];
        let mut places = [Pos2::ZERO; 3];
        let mut drawn = Vec::new();
        let mut output = egui.run_ui(RawInput::default(), |ui| {
            let frame = Frame::<()>::detached(&context, vec2(800.0, 400.0));
            for (place, sets) in places.iter_mut().zip(several) {
                let pad = ui.allocate_response(vec2(40.0, 40.0), Sense::drag());
                frame.control_of_several(&pad, sets);
                *place = pad.rect.center();
            }
            drawn = frame.finish().controls;
        });
        // No renderer takes the font atlas.
        output.textures_delta.clear();
        controls.follow(&egui, drawn);
        assert_eq!(places.map(|at| controls.at(at)), [Some(1), Some(0), None]);

        let press = HostPress::default();
        let taken = places.map(|at| {
            let taken = press.press(&context, controls.sets_at(at), PointerButton::Secondary);
            press.moved(&context);
            press.release(&context, PointerButton::Secondary);
            taken
        });
        assert_eq!(taken, [true, true, false]);
        let phases = [MousePhase::Press, MousePhase::Drag, MousePhase::Release];
        let offered = |indices: &[usize]| phases.map(|phase| (indices.to_vec(), phase, true));
        assert_eq!(host.0.take(), [offered(&[1, 0]), offered(&[0])].concat());
    }
}
