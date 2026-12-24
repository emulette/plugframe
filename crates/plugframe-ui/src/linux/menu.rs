//! The editor's menus, which are popups it draws: X11 has no menus of its own. As a popup, a menu does not hold the
//! host's main thread while it is open.

use egui::text::LayoutJob;
use egui::{
    Align2, Context, FocusDirection, FontId, Key, Rect, ScrollArea, Sense, Stroke, TextStyle, Ui,
    Vec2, pos2, vec2,
};

use crate::menu::Item;

/// Around the items, and beside their text.
const MARGIN: f32 = 6.0;

/// What a check mark takes before the text.
const CHECK: f32 = 18.0;

/// How high a line between groups of items is.
const SEPARATOR: f32 = 9.0;

/// How much higher than its text an item is.
const PADDING: f32 = 8.0;

/// The size in points of a menu of `items`, drawn with the fonts of `egui`, as `lay_out` has it.
pub(crate) fn size(egui: &Context, items: &[Item<usize>]) -> Vec2 {
    let font = TextStyle::Button.resolve(&egui.global_style());
    let (mut width, mut height) = (0.0_f32, 0.0);
    for item in items {
        height += item_height(egui, &font, item);
        if let Item::Choice { label, .. } | Item::Note(label) = item {
            let text = LayoutJob::simple_singleline(
                label.clone(),
                font.clone(),
                egui::Color32::PLACEHOLDER,
            );
            width = width.max(egui.fonts_mut(|fonts| fonts.layout_job(text).size().x));
        }
    }
    vec2(width + CHECK + 4.0 * MARGIN, height + 2.0 * MARGIN).ceil()
}

fn item_height(egui: &Context, font: &FontId, item: &Item<usize>) -> f32 {
    match item {
        Item::Separator => SEPARATOR,
        Item::Choice { .. } | Item::Note(_) => {
            egui.fonts_mut(|fonts| fonts.row_height(font)) + PADDING
        }
    }
}

/// Lays a menu of `items` out over the whole of `ui`: the choice the user made, by the pointer let go over it, as one
/// that opened the menu and is held, or by the keys.
pub(crate) fn lay_out(ui: &mut Ui, items: &[Item<usize>]) -> Option<usize> {
    let whole = ui.max_rect();
    ui.painter().rect_stroke(
        whole,
        0.0,
        ui.visuals().window_stroke,
        egui::StrokeKind::Inside,
    );
    let mut chosen = None;
    let mut choices = Vec::new();
    let inside = whole.shrink(MARGIN);
    ui.scope_builder(egui::UiBuilder::new().max_rect(inside), |ui| {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for item in items {
                if let Some((id, picked)) = lay_out_item(ui, item) {
                    choices.push(id);
                    chosen = chosen.or(picked);
                }
            }
        });
    });
    // The arrow keys move the focus once an item has it.
    if ui.memory(|memory| memory.focused().is_none()) {
        let first = ui.input(|input| {
            if input.key_pressed(Key::ArrowDown) {
                choices.first()
            } else if input.key_pressed(Key::ArrowUp) {
                choices.last()
            } else {
                None
            }
        });
        if let Some(first) = first {
            ui.memory_mut(|memory| {
                // The key would move the focus on from the item it is given to.
                memory.move_focus(FocusDirection::None);
                memory.request_focus(*first);
            });
        }
    }
    chosen
}

/// Lays one item out: for one to choose, its ID, and its choice if the user made it.
fn lay_out_item(ui: &mut Ui, item: &Item<usize>) -> Option<(egui::Id, Option<usize>)> {
    let font = TextStyle::Button.resolve(ui.style());
    let height = item_height(ui.ctx(), &font, item);
    let sense = match item {
        Item::Choice { .. } => Sense::click(),
        Item::Note(_) | Item::Separator => Sense::hover(),
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), sense);
    let write = |ui: &Ui, label: &str, color| {
        let at = pos2(rect.min.x + CHECK + MARGIN, rect.center().y);
        ui.painter()
            .text(at, Align2::LEFT_CENTER, label, font.clone(), color);
    };
    match item {
        Item::Separator => {
            ui.painter().hline(
                rect.x_range(),
                rect.center().y,
                ui.visuals().widgets.noninteractive.bg_stroke,
            );
            None
        }
        Item::Note(label) => {
            write(ui, label, ui.visuals().weak_text_color());
            None
        }
        Item::Choice {
            label,
            checked,
            choice,
        } => {
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, *checked, label)
            });
            let lit = response.contains_pointer() || response.has_focus();
            let look = if lit {
                ui.visuals().widgets.hovered
            } else {
                ui.visuals().widgets.inactive
            };
            if lit {
                ui.painter()
                    .rect_filled(rect, look.corner_radius, look.weak_bg_fill);
            }
            if *checked {
                check(ui, rect, look.fg_stroke);
            }
            write(ui, label, look.text_color());
            let let_go =
                response.contains_pointer() && ui.input(|input| input.pointer.primary_released());
            Some((
                response.id,
                (let_go || response.clicked()).then_some(*choice),
            ))
        }
    }
}

/// Draws a check mark before the text of the item in `rect`, as lines: a font may have none.
fn check(ui: &Ui, rect: Rect, stroke: Stroke) {
    let middle = pos2(rect.min.x + MARGIN + CHECK / 2.0 - 2.0, rect.center().y);
    let points = [vec2(-4.0, 0.0), vec2(-1.0, 3.5), vec2(5.0, -4.0)].map(|to| middle + to);
    ui.painter()
        .line(points.to_vec(), Stroke::new(1.5, stroke.color));
}

#[cfg(test)]
mod tests {
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

    use super::*;

    fn items() -> Vec<Item<usize>> {
        vec![
            Item::Note("Presets".to_owned()),
            Item::Separator,
            Item::choice("Quiet", true, 2),
            Item::choice("Look ahead", false, 3),
        ]
    }

    /// The choices made in frames with `frames`' events, a frame each, in a menu as large as its items.
    fn chosen(egui: &Context, frames: Vec<Vec<Event>>) -> Vec<usize> {
        let items = items();
        let mut made = Vec::new();
        for events in [Vec::new()].into_iter().chain(frames) {
            let input = RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 110.0))),
                ..RawInput::default()
            };
            let mut output = egui.run_ui(input, |ui| made.extend(lay_out(ui, &items)));
            // No renderer takes the font atlas.
            output.textures_delta.clear();
        }
        made
    }

    fn let_go(at: Pos2) -> Vec<Vec<Event>> {
        vec![
            vec![Event::PointerMoved(at)],
            vec![Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        ]
    }

    fn key(key: Key) -> Vec<Event> {
        vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]
    }

    #[test]
    fn the_pointer_let_go_over_an_item_chooses_it_and_over_a_note_nothing() {
        let egui = Context::default();
        chosen(&egui, Vec::new());
        let bottom = size(&egui, &items()).y;
        assert_eq!(chosen(&egui, let_go(pos2(60.0, bottom - 12.0))), [3]);
        assert_eq!(chosen(&egui, let_go(pos2(60.0, 12.0))), []);
    }

    #[test]
    fn the_arrow_keys_and_enter_choose_an_item() {
        let keys = |keys: &[Key]| keys.iter().copied().map(key).collect();
        assert_eq!(
            chosen(&Context::default(), keys(&[Key::ArrowDown, Key::Enter])),
            [2]
        );
        assert_eq!(
            chosen(&Context::default(), keys(&[Key::ArrowUp, Key::Enter])),
            [3]
        );
    }

    #[test]
    fn a_menu_is_as_wide_as_its_longest_item() {
        let egui = Context::default();
        chosen(&egui, Vec::new());
        let short = size(&egui, &[Item::choice("a", false, 0)]);
        let long = size(&egui, &[Item::choice("a much longer item", false, 0)]);
        assert!(short.x < long.x, "{short} {long}");
        assert_eq!(short.y, long.y);
    }
}
