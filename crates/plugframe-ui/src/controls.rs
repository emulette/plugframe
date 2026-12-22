//! Where the editor's last frame drew the controls of the plugin's parameters, for a host that asks which parameter is at
//! a place.

use std::cell::RefCell;

use egui::{Context, LayerId, Pos2, Rect};

/// A parameter's control as a frame drew it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Control {
    /// Where it is, in points, as much of it as shows.
    pub(crate) rect: Rect,
    pub(crate) layer: LayerId,
    /// The parameter's index.
    pub(crate) index: usize,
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

    /// The index of the parameter whose control is at `at`, in points: the last drawn there, unless something else,
    /// as a menu drawn with egui, is over it.
    pub(crate) fn at(&self, at: Pos2) -> Option<usize> {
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
            .map(|control| control.index)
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

    use egui::{Area, Id, Order, RawInput, pos2, vec2};
    use plugframe::{EditorContext, NoHost, Param, Parameter, Parameters, Range};

    use super::*;
    use crate::Frame;
    use crate::widgets;

    const LIST: [Parameter; 2] = [
        Parameter::new("gain", "Gain", Range::Linear { min: 0.0, max: 1.0 }, 0.5),
        Parameter::new("mute", "Mute", Range::Toggle, 0.0),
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
}
