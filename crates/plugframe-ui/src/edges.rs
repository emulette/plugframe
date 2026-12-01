//! The edges that resize the editor in a host's view: its right and bottom edges, and a grip at its bottom right corner,
//! which the editor draws over itself when it has resize limits. AU and AAX hosts have no window edges that resize an
//! editor, and these stand in for them; in VST3 and CLAP hosts they resize it as the window's edges do.

use egui::{CursorIcon, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use plugframe::ResizeLimits;

/// How wide an edge is, in points.
const EDGE: f32 = 4.0;
/// How large the grip at the corner is, in points.
const GRIP: f32 = 12.0;
/// How far the grip's lines stay from the editor's right and bottom, in points.
const GRIP_INSET: f32 = 4.0;

/// Draws the edges over the editor that `ui` lays out, `size` logical pixels at egui's zoom `zoom`, and gives the size,
/// in logical pixels within `limits`, that the user has dragged them to: from the size the editor had as the drag
/// started, so that a host taking a while to resize the view loses none of it. `None` while none is dragged, or while
/// the size stays.
pub(crate) fn dragged(ui: &mut Ui, limits: &ResizeLimits, size: Vec2, zoom: f32) -> Option<Vec2> {
    let editor = ui.max_rect();
    let id = ui.scope_id().with("plugframe.resize");
    let right = Rect::from_min_max(
        pos2(editor.right() - EDGE, editor.top()),
        editor.right_bottom(),
    );
    let bottom = Rect::from_min_max(
        pos2(editor.left(), editor.bottom() - EDGE),
        editor.right_bottom(),
    );
    let corner = Rect::from_min_max(
        editor.right_bottom() - Vec2::splat(GRIP),
        editor.right_bottom(),
    );
    // The corner last, so that it takes the pointer where it is over an edge too.
    let edges = [
        (right, vec2(1.0, 0.0), CursorIcon::ResizeHorizontal),
        (bottom, vec2(0.0, 1.0), CursorIcon::ResizeVertical),
        (corner, vec2(1.0, 1.0), CursorIcon::ResizeNwSe),
    ];
    let mut moved = None;
    for (index, (rect, axes, cursor)) in edges.into_iter().enumerate() {
        let response = ui
            .interact(rect, id.with(index), Sense::drag())
            .on_hover_cursor(cursor);
        if response.drag_started() {
            ui.data_mut(|data| data.insert_temp(id, size));
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(cursor);
            let origin = ui.input(|input| input.pointer.press_origin());
            if let (Some(origin), Some(now)) = (origin, response.interact_pointer_pos()) {
                moved = Some((now - origin) * axes);
            }
        }
    }
    paint_grip(ui, corner);
    let start = ui.data(|data| data.get_temp::<Vec2>(id))?;
    let wanted = start + moved? * zoom;
    let (width, height) = limits.constrain(f64::from(wanted.x), f64::from(wanted.y));
    let wanted = vec2(width as f32, height as f32);
    (wanted != size).then_some(wanted)
}

/// Two short diagonal lines in the corner, brighter while the pointer is over it, far enough inside the corner that a
/// macOS host window's rounded corner leaves them whole.
fn paint_grip(ui: &Ui, corner: Rect) {
    let visuals = ui.visuals();
    let colour = if ui.rect_contains_pointer(corner) {
        visuals.strong_text_color()
    } else {
        visuals.weak_text_color()
    };
    let tip = corner.right_bottom();
    for offset in [GRIP_INSET + 2.0, GRIP_INSET + 6.0] {
        ui.painter().line_segment(
            [
                pos2(tip.x - offset, tip.y - GRIP_INSET),
                pos2(tip.x - GRIP_INSET, tip.y - offset),
            ],
            Stroke::new(1.0, colour),
        );
    }
}

#[cfg(test)]
mod tests {
    use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput};

    use super::*;

    const LIMITS: ResizeLimits = ResizeLimits {
        min: (300.0, 200.0),
        max: (900.0, 600.0),
        aspect_ratio: None,
    };

    /// The size each frame's events drag the edges of an editor of `size` logical pixels at `zoom` to, after two frames
    /// without events: egui takes the zoom in the first, and finds what the pointer is over from the frame before.
    fn drag(size: Vec2, zoom: f32, frames: &[Vec<Event>]) -> Vec<Option<Vec2>> {
        let context = Context::default();
        context.set_zoom_factor(zoom);
        let none = Vec::new();
        [&none, &none]
            .into_iter()
            .chain(frames)
            .map(|events| {
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size / zoom)),
                    events: events.clone(),
                    ..RawInput::default()
                };
                let mut wanted = None;
                let mut output =
                    context.run_ui(input, |ui| wanted = dragged(ui, &LIMITS, size, zoom));
                // No renderer takes the font atlas.
                output.textures_delta.clear();
                wanted
            })
            .skip(2)
            .collect()
    }

    fn press(at: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn the_corner_dragged_resizes_both_ways_from_the_size_at_the_start_in_logical_pixels() {
        // An editor of 400 by 300 logical pixels at 200%: 200 by 150 points, its corner at (198, 148).
        let size = vec2(400.0, 300.0);
        let corner = pos2(198.0, 148.0);
        let wanted = drag(
            size,
            2.0,
            &[
                vec![Event::PointerMoved(corner), press(corner, true)],
                vec![Event::PointerMoved(corner + vec2(30.0, 20.0))],
                // The host has not resized the view yet: the drag still counts from where it started.
                vec![Event::PointerMoved(corner + vec2(40.0, 25.0))],
            ],
        );
        assert_eq!(
            wanted[1..],
            [Some(vec2(460.0, 340.0)), Some(vec2(480.0, 350.0))]
        );
    }

    #[test]
    fn an_edge_resizes_its_own_way_within_the_limits() {
        let size = vec2(400.0, 300.0);
        let right = pos2(398.0, 100.0);
        let wanted = drag(
            size,
            1.0,
            &[
                vec![Event::PointerMoved(right), press(right, true)],
                vec![Event::PointerMoved(right + vec2(800.0, 50.0))],
                vec![
                    Event::PointerMoved(right + vec2(800.0, 50.0)),
                    press(right, false),
                ],
                vec![Event::PointerMoved(right + vec2(900.0, 50.0))],
            ],
        );
        assert_eq!(
            wanted[1],
            Some(vec2(900.0, 300.0)),
            "the right edge, at the widest"
        );
        assert_eq!(wanted[3], None, "released, the edge no longer resizes");
    }
}
