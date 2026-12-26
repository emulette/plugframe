//! Where a window the editor opens beside it, and a popup it opens, go on the screen, and the place the editor's own
//! window takes on a monitor of another scale.

use egui::{Pos2, Rect, Vec2, pos2};

/// How far a popup stays from the edges of the screen's work area, in logical pixels.
pub(crate) const MARGIN: f32 = 4.0;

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

/// Where a popup `size` large goes, under the rectangle `anchor` in the editor, both with y down, within the work area
/// `work` of the screen it opens on: its top left corner at the anchor's bottom left, or its bottom left at the
/// anchor's top left where it has no room below and more above; no larger than the work area less `margin` on each
/// side, and moved in as far as it must to stay within that.
pub(crate) fn popup(work: Rect, anchor: Rect, size: Vec2, margin: f32) -> Rect {
    let room = work.shrink(margin);
    let size = size.min(room.size());
    let below = room.max.y - anchor.max.y;
    let above = anchor.min.y - room.min.y;
    let y = if size.y > below && above > below {
        anchor.min.y - size.y
    } else {
        anchor.max.y
    };
    within(room, pos2(anchor.min.x, y), size)
}

/// Where a popup `size` large goes that a popup opens beside its row `row`, both with y down, within the work area
/// `work` of the screen the row is on: to the right of the row, or to its left where it has no room on the right and
/// more on the left, its top along the row's; as large, and moved in, as `popup` has it.
pub(crate) fn under_popup(work: Rect, row: Rect, size: Vec2, margin: f32) -> Rect {
    let room = work.shrink(margin);
    let size = size.min(room.size());
    let right = room.max.x - row.max.x;
    let left = row.min.x - room.min.x;
    let x = if size.x > right && left > right {
        row.min.x - size.x
    } else {
        row.max.x
    };
    within(room, pos2(x, row.min.y), size)
}

/// A rectangle `size` large at `corner`, moved in as far as it must to stay within `room`, which is at least as large.
fn within(room: Rect, corner: Pos2, size: Vec2) -> Rect {
    Rect::from_min_size(corner.min(room.max - size).max(room.min), size)
}

/// The DPIs a window is scaled between: wider than the scales Windows offers, 100% to 500% of 96.
#[cfg(any(windows, test))]
const DPIS: std::ops::RangeInclusive<u32> = 48..=960;

/// The place of a window at `rect`, in pixels, as it goes from a DPI of `old` to one of `new`: its top left corner
/// stays, and its size is as many logical pixels, to the nearest pixel; `None` where the DPI stays, or either is none a
/// monitor has.
#[cfg(any(windows, test))]
pub(crate) fn scaled(rect: Rect, old: u32, new: u32) -> Option<Rect> {
    if old == new || !DPIS.contains(&old) || !DPIS.contains(&new) {
        return None;
    }
    let size = rect.size() * (new as f32 / old as f32);
    Some(Rect::from_min_size(rect.min, size.round()))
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

    const MENU: Vec2 = vec2(200.0, 300.0);

    #[test]
    fn a_popup_opens_under_its_anchor() {
        assert_eq!(
            popup(WORK, rect(100.0, 200.0, 80.0, 20.0), MENU, MARGIN),
            rect(100.0, 220.0, 200.0, 300.0)
        );
    }

    #[test]
    fn a_popup_with_no_room_below_and_more_above_opens_over_its_anchor() {
        assert_eq!(
            popup(WORK, rect(100.0, 700.0, 80.0, 20.0), MENU, MARGIN),
            rect(100.0, 400.0, 200.0, 300.0)
        );
    }

    #[test]
    fn a_popup_with_less_room_above_stays_under_its_anchor_moved_up_onto_the_screen() {
        assert_eq!(
            popup(
                WORK,
                rect(100.0, 400.0, 80.0, 20.0),
                vec2(200.0, 600.0),
                MARGIN
            ),
            rect(100.0, 296.0, 200.0, 600.0)
        );
    }

    #[test]
    fn a_popup_at_the_screen_s_right_edge_moves_in_by_the_margin() {
        assert_eq!(
            popup(WORK, rect(1400.0, 200.0, 30.0, 20.0), MENU, MARGIN),
            rect(1236.0, 220.0, 200.0, 300.0)
        );
    }

    #[test]
    fn a_popup_larger_than_the_screen_shrinks_to_it_less_the_margins() {
        assert_eq!(
            popup(
                WORK,
                rect(100.0, 200.0, 80.0, 20.0),
                vec2(200.0, 2000.0),
                MARGIN
            ),
            rect(100.0, 29.0, 200.0, 867.0)
        );
    }

    #[test]
    fn a_popup_opens_on_the_screen_its_anchor_is_on() {
        let work = rect(1440.0, 0.0, 1920.0, 1080.0);
        assert_eq!(
            popup(work, rect(1500.0, 100.0, 80.0, 20.0), MENU, MARGIN),
            rect(1500.0, 120.0, 200.0, 300.0)
        );
    }

    #[test]
    fn a_popup_under_a_popup_opens_to_the_right_of_its_row() {
        assert_eq!(
            under_popup(WORK, rect(100.0, 260.0, 200.0, 20.0), MENU, MARGIN),
            rect(300.0, 260.0, 200.0, 300.0)
        );
    }

    #[test]
    fn a_popup_under_a_popup_with_no_room_on_the_right_opens_to_the_left() {
        assert_eq!(
            under_popup(WORK, rect(1100.0, 260.0, 200.0, 20.0), MENU, MARGIN),
            rect(900.0, 260.0, 200.0, 300.0)
        );
    }

    #[test]
    fn a_popup_under_a_popup_near_the_bottom_moves_up_onto_the_screen() {
        assert_eq!(
            under_popup(WORK, rect(100.0, 800.0, 200.0, 20.0), MENU, MARGIN),
            rect(300.0, 596.0, 200.0, 300.0)
        );
    }
    #[test]
    fn a_window_keeps_its_corner_and_its_logical_size_at_another_dpi() {
        let at = rect(-30.0, 40.0, 401.0, 300.0);
        assert_eq!(scaled(at, 96, 144), Some(rect(-30.0, 40.0, 602.0, 450.0)));
        assert_eq!(scaled(at, 192, 96), Some(rect(-30.0, 40.0, 201.0, 150.0)));
        for (old, new) in [(96, 96), (0, 96), (96, 0), (96, u32::MAX), (u32::MAX, 96)] {
            assert_eq!(scaled(at, old, new), None, "{old} to {new}");
        }
    }
}
