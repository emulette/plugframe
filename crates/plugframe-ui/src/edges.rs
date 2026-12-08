//! The edges that resize the editor in a host's view: its right and bottom edges, and a grip at its bottom right corner,
//! which the editor draws over itself when it has resize limits. AU and AAX hosts have no window edges that resize an
//! editor, and these stand in for them; in VST3 and CLAP hosts they resize it as the window's edges do.
//!
//! A drag is measured on the screen where the system says where the pointer is: a host that moves the editor within
//! its window as it resizes, as Logic Pro centres it in a window wider than it, moves it under the pointer, and the
//! drag measured within the editor would follow the editor rather than the hand.

use egui::{CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use plugframe::ResizeLimits;

/// How wide an edge is, in points.
const EDGE: f32 = 4.0;
/// How large the grip at the corner is, in points.
const GRIP: f32 = 16.0;
/// How far the grip's lines stay from the editor's right and bottom, in points.
const GRIP_INSET: f32 = 3.0;
/// How wide the grip's lines are, in points.
const GRIP_LINE: f32 = 1.5;

/// Where a drag started: the editor's size then, and the pointer on the screen, in logical pixels, where it is known.
#[derive(Clone, Copy)]
struct Start {
    size: Vec2,
    on_screen: Option<Pos2>,
}

/// Draws the edges over the editor that `ui` lays out, along its window's edges however far the layout runs past them,
/// `size` logical pixels at egui's zoom `zoom`, and gives the size, in logical pixels within `limits`, that the user
/// has dragged them to: from the size the editor had as the drag started, so that a host taking a while to resize the
/// view loses none of it, by as far as the pointer moved on the screen, where `on_screen` gives it, in logical pixels,
/// or else within the editor; and no larger than `fit`, the room the screen leaves the editor, where it is known,
/// unless the drag started larger. With the limits' proportions, an edge sets its own side and the other follows it,
/// and the corner the smaller of the two it was dragged to. `None` while none is dragged, or while the size stays.
pub(crate) fn dragged(
    ui: &mut Ui,
    limits: &ResizeLimits,
    size: Vec2,
    zoom: f32,
    on_screen: Option<Pos2>,
    fit: Option<Vec2>,
) -> Option<Vec2> {
    // The window's, not the layout's, which grows past the window as what the editor lays out does.
    let editor = ui.ctx().content_rect();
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
    let mut along = None;
    for (index, (rect, axes, cursor)) in edges.into_iter().enumerate() {
        let response = ui
            .interact(rect, id.with(index), Sense::drag())
            .on_hover_cursor(cursor);
        if response.drag_started() {
            ui.data_mut(|data| data.insert_temp(id, Start { size, on_screen }));
        }
        if response.dragged() {
            ui.ctx().set_cursor_icon(cursor);
            along = Some(axes);
            let started = ui.data(|data| data.get_temp::<Start>(id));
            moved = match (started.and_then(|start| start.on_screen), on_screen) {
                (Some(origin), Some(now)) => Some((now - origin) * axes),
                _ => {
                    let origin = ui.input(|input| input.pointer.press_origin());
                    origin
                        .zip(response.interact_pointer_pos())
                        .map(|(origin, now)| (now - origin) * axes * zoom)
                }
            };
        }
    }
    paint_grip(ui, corner);
    let start = ui.data(|data| data.get_temp::<Start>(id))?;
    let mut wanted = start.size + moved?;
    if let Some((across, down)) = limits.aspect_ratio {
        let ratio = across as f32 / down as f32;
        match along {
            Some(axes) if axes == vec2(1.0, 0.0) => wanted.y = wanted.x / ratio,
            Some(axes) if axes == vec2(0.0, 1.0) => wanted.x = wanted.y * ratio,
            _ => {}
        }
    }
    let (width, height) = limits.constrain(f64::from(wanted.x), f64::from(wanted.y));
    let wanted = vec2(width as f32, height as f32);
    // A drag past the screen's edge would ask the host in each frame for a size it keeps off the screen, which Logic
    // Pro stalls on: the drag stops at the screen's edge, in the limits' proportions where they have them.
    let wanted = match fit.map(|fit| fit.max(start.size)) {
        Some(room) if limits.aspect_ratio.is_some() => {
            wanted * (room.x / wanted.x).min(room.y / wanted.y).min(1.0)
        }
        Some(room) => wanted.min(room),
        None => wanted,
    };
    (wanted != size).then_some(wanted)
}

/// Three diagonal lines in the corner, in the text's colour and brighter while the pointer is over it, far enough
/// inside the corner that a macOS host window's rounded corner leaves them whole.
fn paint_grip(ui: &Ui, corner: Rect) {
    let visuals = ui.visuals();
    let colour = if ui.rect_contains_pointer(corner) {
        visuals.strong_text_color()
    } else {
        visuals.text_color()
    };
    let tip = corner.right_bottom();
    for offset in [GRIP_INSET + 3.0, GRIP_INSET + 7.0, GRIP_INSET + 11.0] {
        ui.painter().line_segment(
            [
                pos2(tip.x - offset, tip.y - GRIP_INSET),
                pos2(tip.x - GRIP_INSET, tip.y - offset),
            ],
            Stroke::new(GRIP_LINE, colour),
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

    /// The size each frame's events drag the edges of an editor of `size` logical pixels at `zoom` to, within `limits` and
    /// the room `fit` the screen leaves, after two frames without events: egui takes the zoom in the first, and finds what
    /// the pointer is over from the frame before.
    fn drag(
        limits: &ResizeLimits,
        fit: Option<Vec2>,
        size: Vec2,
        zoom: f32,
        frames: &[Vec<Event>],
    ) -> Vec<Option<Vec2>> {
        let frames: Vec<_> = frames.iter().map(|events| (events.clone(), None)).collect();
        drag_on_screen(limits, fit, size, zoom, Vec2::ZERO, &frames)
    }

    /// As `drag`, the editor laying out `content` points before the edges are drawn, and with where each frame has the
    /// pointer on the screen.
    fn drag_on_screen(
        limits: &ResizeLimits,
        fit: Option<Vec2>,
        size: Vec2,
        zoom: f32,
        content: Vec2,
        frames: &[(Vec<Event>, Option<Pos2>)],
    ) -> Vec<Option<Vec2>> {
        let context = Context::default();
        context.set_zoom_factor(zoom);
        let none = (Vec::new(), None);
        [&none, &none]
            .into_iter()
            .chain(frames)
            .map(|(events, on_screen)| {
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size / zoom)),
                    events: events.clone(),
                    ..RawInput::default()
                };
                let mut wanted = None;
                let mut output = context.run_ui(input, |ui| {
                    ui.allocate_space(content);
                    wanted = dragged(ui, limits, size, zoom, *on_screen, fit);
                });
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
            &LIMITS,
            None,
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
    fn a_drag_on_the_screen_counts_though_the_host_moves_the_editor_under_the_pointer() {
        // The host centres the editor in its window as it widens: the pointer stays over the same point of the editor,
        // and moves on the screen as far as the editor's right edge does.
        let size = vec2(400.0, 300.0);
        let corner = pos2(398.0, 298.0);
        let screen = pos2(900.0, 700.0);
        let wanted = drag_on_screen(
            &LIMITS,
            None,
            size,
            1.0,
            Vec2::ZERO,
            &[
                (
                    vec![Event::PointerMoved(corner), press(corner, true)],
                    Some(screen),
                ),
                (
                    vec![Event::PointerMoved(corner + vec2(10.0, 20.0))],
                    Some(screen + vec2(20.0, 20.0)),
                ),
                (
                    vec![Event::PointerMoved(corner + vec2(10.0, 30.0))],
                    Some(screen + vec2(40.0, 30.0)),
                ),
            ],
        );
        assert_eq!(
            wanted[1..],
            [Some(vec2(420.0, 320.0)), Some(vec2(440.0, 330.0))]
        );
    }

    #[test]
    fn an_edge_resizes_its_own_way_within_the_limits() {
        let size = vec2(400.0, 300.0);
        let right = pos2(398.0, 100.0);
        let wanted = drag(
            &LIMITS,
            None,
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

    #[test]
    fn a_drag_past_the_screen_s_edge_stops_at_it() {
        let size = vec2(400.0, 300.0);
        let corner = pos2(398.0, 298.0);
        let frames = [
            vec![Event::PointerMoved(corner), press(corner, true)],
            vec![Event::PointerMoved(corner + vec2(300.0, 300.0))],
        ];
        // Free proportions: each side stops at the room the screen leaves it.
        let wanted = drag(&LIMITS, Some(vec2(800.0, 450.0)), size, 1.0, &frames);
        assert_eq!(wanted[1], Some(vec2(700.0, 450.0)));
        // The limits' proportions kept: both sides stop as the first reaches its edge.
        let proportional = ResizeLimits {
            aspect_ratio: Some((4, 3)),
            ..LIMITS
        };
        let wanted = drag(&proportional, Some(vec2(800.0, 450.0)), size, 1.0, &frames);
        assert_eq!(wanted[1], Some(vec2(600.0, 450.0)));
        // A drag that started larger than the room grows no further, and is not made smaller by it either.
        let wanted = drag(&LIMITS, Some(vec2(350.0, 250.0)), size, 1.0, &frames);
        assert_eq!(wanted[1], None);
    }

    #[test]
    fn the_edges_are_the_window_s_though_the_layout_runs_past_it() {
        // An editor of 400 by 300 whose layout runs on to 500 by 450: its corner is the window's, at (398, 298).
        let size = vec2(400.0, 300.0);
        let corner = pos2(398.0, 298.0);
        let wanted = drag_on_screen(
            &LIMITS,
            None,
            size,
            1.0,
            vec2(500.0, 450.0),
            &[
                (vec![Event::PointerMoved(corner), press(corner, true)], None),
                (vec![Event::PointerMoved(corner + vec2(20.0, 10.0))], None),
            ],
        );
        assert_eq!(wanted[1], Some(vec2(420.0, 310.0)));
    }

    #[test]
    fn with_the_limits_proportions_an_edge_sets_its_side_and_the_other_follows() {
        let proportional = ResizeLimits {
            aspect_ratio: Some((4, 3)),
            ..LIMITS
        };
        let size = vec2(400.0, 300.0);
        let right = pos2(398.0, 100.0);
        let bottom = pos2(100.0, 298.0);
        let drags = |from: Pos2, by: Vec2| {
            drag(
                &proportional,
                None,
                size,
                1.0,
                &[
                    vec![Event::PointerMoved(from), press(from, true)],
                    vec![Event::PointerMoved(from + by)],
                ],
            )[1]
        };
        assert_eq!(
            drags(right, vec2(80.0, 0.0)),
            Some(vec2(480.0, 360.0)),
            "wider"
        );
        assert_eq!(
            drags(right, vec2(-40.0, 0.0)),
            Some(vec2(360.0, 270.0)),
            "narrower"
        );
        assert_eq!(
            drags(bottom, vec2(0.0, 30.0)),
            Some(vec2(440.0, 330.0)),
            "taller"
        );
        // Past the most, 900 by 600, the side that follows keeps to it, and the proportions hold.
        assert_eq!(
            drags(right, vec2(600.0, 0.0)),
            Some(vec2(800.0, 600.0)),
            "past the most"
        );
    }
}
