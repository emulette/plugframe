//! What a window keeps of the pointer: how far it moved, which egui is told beside where it is, and the buttons of a
//! mouse held, while which a frame may have the pointer held where it is.

use std::cell::Cell;

use egui::{Context, Event, PointerButton, Pos2, Vec2};

/// Where the pointer was last, for how far it moves. egui takes the movement of a pointer from its places until it is
/// told one as a movement, and from then on from those alone: it is told each move both ways, so that a drag's movement
/// (`Response::drag_motion`) is right whether or not the pointer was ever held.
#[derive(Default)]
pub(crate) struct Movement {
    /// In points; `None` outside the window, but for a drag that leaves it.
    last: Cell<Option<Pos2>>,
}

impl Movement {
    /// egui's events of the pointer coming to `to`.
    pub(crate) fn to(&self, to: Pos2) -> [Event; 2] {
        let by = self
            .last
            .replace(Some(to))
            .map_or(Vec2::ZERO, |last| to - last);
        [Event::PointerMoved(to), Event::MouseMoved(by)]
    }

    /// Where a button `egui` has held is released while the pointer is outside the window: where the pointer was last,
    /// or where the button was pressed; `None` where no button is held.
    pub(crate) fn press_at(&self, egui: &Context) -> Option<Pos2> {
        self.last
            .get()
            .or_else(|| egui.input(|input| input.pointer.press_origin()))
    }

    /// The pointer left the window, with a button held if it is `dragging`: a drag goes on from where it was.
    pub(crate) fn left(&self, dragging: bool) {
        if !dragging {
            self.last.set(None);
        }
    }
}

/// The buttons held of those pressed in the window, and whether they may have the pointer held.
#[derive(Default)]
pub(crate) struct Held {
    /// A bit for each button.
    buttons: Cell<u8>,
    /// Whether the pointer may be held until they are all released.
    holds: Cell<bool>,
}

impl Held {
    /// `button` was pressed, on a mouse if `by_mouse`, rather than by a finger or a pen, which are where they are.
    pub(crate) fn press(&self, button: PointerButton, by_mouse: bool) {
        // The system tells the window of these buttons alone whether they are still held.
        let known = matches!(
            button,
            PointerButton::Primary | PointerButton::Secondary | PointerButton::Middle
        );
        if known && self.buttons.replace(self.buttons.get() | 1 << button as u8) == 0 {
            self.holds.set(by_mouse);
        }
    }

    /// `button` was released.
    pub(crate) fn release(&self, button: PointerButton) {
        self.buttons.set(self.buttons.get() & !(1 << button as u8));
    }

    /// The system does not hold the pointer, or took it from the window, or the buttons were released without its
    /// knowing: the pointer is not held before the next press.
    pub(crate) fn lose(&self) {
        self.buttons.set(0);
    }

    /// Whether a button is held.
    pub(crate) fn any(&self) -> bool {
        self.buttons.get() != 0
    }

    /// Whether a button of a mouse is held, so that a frame may have the pointer held.
    pub(crate) fn may_hold(&self) -> bool {
        self.any() && self.holds.get()
    }
}

/// Whether the release of a button held in the window went elsewhere, by whether the system says on two looks in a row
/// that none is held: on one alone, the release may be on its way to the window, behind the timer that looks.
#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
pub(crate) struct Unheard(Cell<bool>);

#[cfg(any(target_os = "macos", test))]
impl Unheard {
    /// Whether the release is lost, `missing` being whether the window has a button held that the system has not.
    pub(crate) fn is_lost(&self, missing: bool) -> bool {
        self.0.replace(missing) && missing
    }
}

#[cfg(test)]
mod tests {
    use egui::{Modifiers, RawInput, Sense, pos2, vec2};

    use super::*;

    #[test]
    fn a_drag_moves_as_far_whether_the_pointer_moves_or_is_held() {
        let egui = Context::default();
        // A frame of a knob; how far a drag of it moved, and where egui has the pointer.
        let run = |events: Vec<Event>| {
            let input = RawInput {
                events,
                ..RawInput::default()
            };
            let mut dragged = Vec2::ZERO;
            let mut output = egui.run_ui(input, |ui| {
                dragged = ui
                    .allocate_response(vec2(40.0, 40.0), Sense::drag())
                    .drag_motion();
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            (dragged, egui.pointer_latest_pos())
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let movement = Movement::default();
        let [start, away] = [pos2(20.0, 20.0), pos2(26.0, 12.0)];
        run(Vec::new());
        run(movement.to(start).to_vec());
        run(vec![button(start, true)]);
        assert_eq!(
            run(movement.to(away).to_vec()),
            (vec2(6.0, -8.0), Some(away))
        );
        let held = vec2(500.0, -3.0);
        assert_eq!(run(vec![Event::MouseMoved(held)]), (held, Some(away)));
        assert_eq!(run(Vec::new()).0, Vec2::ZERO);
        // Let go of, it moves on from where it was held, outside the window too.
        movement.left(true);
        assert_eq!(
            run(movement.to(start).to_vec()),
            (vec2(-6.0, 8.0), Some(start))
        );
        run(vec![button(start, false)]);
        movement.left(false);
        assert_eq!(movement.to(away)[1], Event::MouseMoved(Vec2::ZERO));
    }

    #[test]
    fn the_pointer_may_be_held_while_a_button_of_a_mouse_is_until_it_is_lost() {
        let held = Held::default();
        assert!(!held.may_hold());
        held.press(PointerButton::Primary, true);
        held.press(PointerButton::Secondary, true);
        held.release(PointerButton::Primary);
        assert!(held.may_hold());
        held.release(PointerButton::Secondary);
        assert!(!held.may_hold());

        held.press(PointerButton::Primary, false);
        assert!(held.any() && !held.may_hold(), "a finger or a pen");
        held.release(PointerButton::Primary);

        held.press(PointerButton::Primary, true);
        held.lose();
        assert!(!held.may_hold());
        held.press(PointerButton::Primary, true);
        assert!(held.may_hold());
    }

    #[test]
    fn a_button_released_outside_the_window_is_released_where_the_pointer_was() {
        let egui = Context::default();
        let run = |events: Vec<Event>| {
            let input = RawInput {
                events,
                ..RawInput::default()
            };
            let mut output = egui.run_ui(input, |_| {});
            // No renderer takes the font atlas.
            output.textures_delta.clear();
        };
        let (pressed, dragged) = (pos2(10.0, 10.0), pos2(30.0, 10.0));
        let movement = Movement::default();
        run(movement.to(pressed).into());
        run(vec![Event::PointerButton {
            pos: pressed,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        run(movement.to(dragged).into());
        movement.left(true);
        run(vec![Event::PointerGone]);
        assert_eq!(movement.press_at(&egui), Some(dragged));
        // The system took the pointer from the window.
        movement.left(false);
        assert_eq!(movement.press_at(&egui), Some(pressed));
        run(crate::drag_out::releases(&egui, pressed, Modifiers::NONE));
        assert_eq!(movement.press_at(&egui), None);
    }

    #[test]
    fn a_release_is_lost_once_two_looks_in_a_row_miss_it() {
        let unheard = Unheard::default();
        let looks = [true, false, true, true, false];
        assert_eq!(
            looks.map(|missing| unheard.is_lost(missing)),
            [false, false, false, true, false]
        );
    }
}
