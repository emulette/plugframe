//! Where a window the editor opens beside it goes on the screen.

use egui::{Pos2, Rect, Vec2, pos2};

/// The top left corner of a window `size` large, beside the window `over` that opened it, both with y down and the
/// window's frame included, within the work area `work` of the screen `over` is on: to the right of `over`, or to its
/// left where the right has no room, its top along `over`'s; moved in as far as it must to stay within the work area,
/// and to its left and top edges where it is larger.
pub(crate) fn beside(work: Rect, over: Rect, size: Vec2) -> Pos2 {
    let x = if over.max.x + size.x <= work.max.x {
        over.max.x
    } else if over.min.x - size.x >= work.min.x {
        over.min.x - size.x
    } else {
        work.max.x - size.x
    };
    let y = over.min.y.min(work.max.y - size.y);
    pos2(x.max(work.min.x), y.max(work.min.y))
}

#[cfg(test)]
mod tests {
    use egui::vec2;

    use super::*;

    const WORK: Rect = Rect::from_min_max(pos2(0.0, 25.0), pos2(1440.0, 900.0));
    const ABOUT: Vec2 = vec2(320.0, 240.0);

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(width, height))
    }

    #[test]
    fn a_window_opens_to_the_right_of_the_one_that_opened_it() {
        assert_eq!(
            beside(WORK, rect(100.0, 200.0, 600.0, 400.0), ABOUT),
            pos2(700.0, 200.0)
        );
    }

    #[test]
    fn a_window_with_no_room_to_the_right_opens_to_the_left() {
        assert_eq!(
            beside(WORK, rect(800.0, 200.0, 600.0, 400.0), ABOUT),
            pos2(480.0, 200.0)
        );
    }

    #[test]
    fn a_window_with_room_on_neither_side_stays_on_the_screen() {
        // An editor as wide as the screen: the window goes over it at the screen's right edge.
        assert_eq!(
            beside(WORK, rect(0.0, 25.0, 1440.0, 400.0), ABOUT),
            pos2(1120.0, 25.0)
        );
    }

    #[test]
    fn a_window_near_the_bottom_moves_up_onto_the_screen() {
        assert_eq!(
            beside(WORK, rect(100.0, 800.0, 600.0, 100.0), ABOUT),
            pos2(700.0, 660.0)
        );
    }

    #[test]
    fn a_window_beside_one_above_the_screen_opens_at_its_top() {
        assert_eq!(
            beside(WORK, rect(100.0, -50.0, 600.0, 400.0), ABOUT),
            pos2(700.0, 25.0)
        );
    }

    #[test]
    fn a_window_larger_than_the_screen_opens_at_its_top_left() {
        assert_eq!(
            beside(WORK, rect(100.0, 200.0, 600.0, 400.0), vec2(2000.0, 1200.0)),
            pos2(0.0, 25.0)
        );
    }

    #[test]
    fn a_window_beside_one_on_a_second_screen_stays_on_that_screen() {
        let work = rect(1440.0, 0.0, 1920.0, 1080.0);
        assert_eq!(
            beside(work, rect(3000.0, 100.0, 300.0, 300.0), ABOUT),
            pos2(2680.0, 100.0)
        );
    }
}
