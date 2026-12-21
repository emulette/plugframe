//! The badge an editor shows over itself as it runs from a hot reload shell: which generation of the plugin's library
//! it is, and the last build the shell did not swap in for it, with why. A release build has no shell and no badge.

use std::time::Duration;

use egui::{Align2, Area, Color32, Context, Frame, Id, Margin, Order, RichText};
use plugframe::wrapper::hot_reload::Status;

/// How long the badge stands out after the shell told the library its generation: as the editor of a new build opens.
const FRESH_FOR: Duration = Duration::from_millis(1500);
/// How often the editor draws again while the badge stands out, so that it stops standing out on time.
const FRESH_REPAINT: Duration = Duration::from_millis(100);
/// How often the editor draws again otherwise, to show a refusal about as soon as the shell's log has it.
const REFUSAL_REPAINT: Duration = Duration::from_millis(500);
/// How far the badge stays from the editor's top right corner, in points.
const INSET: f32 = 6.0;
/// How wide a refusal's text runs before it wraps, in points: room for the shell's longest reason in two lines.
const REFUSAL_WIDTH: f32 = 260.0;

/// The badge's background: dark enough for its text over an editor of any colors.
const FILL: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 190);
/// Its background as it stands out.
const FRESH_FILL: Color32 = Color32::from_rgb(30, 120, 60);
const TEXT: Color32 = Color32::from_rgb(235, 235, 235);
const REFUSAL_TEXT: Color32 = Color32::from_rgb(255, 180, 80);

/// Draws the badge over the editor `context` draws, for `status`; nothing for none.
pub(crate) fn badge(context: &Context, status: Option<&Status>) {
    let Some(status) = status else {
        return;
    };
    let fresh = status.told.elapsed() < FRESH_FOR;
    context.request_repaint_after(if fresh {
        FRESH_REPAINT
    } else {
        REFUSAL_REPAINT
    });
    Area::new(Id::unique("plugframe hot reload badge"))
        .order(Order::Foreground)
        .anchor(Align2::RIGHT_TOP, [-INSET, INSET])
        .interactable(false)
        .show(context, |ui| {
            Frame::NONE
                .fill(if fresh { FRESH_FILL } else { FILL })
                .corner_radius(4)
                .inner_margin(Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("hot reload · gen {}", status.generation))
                            .small()
                            .color(TEXT),
                    );
                    if let Some((generation, why)) = &status.refused {
                        ui.set_max_width(REFUSAL_WIDTH);
                        ui.label(
                            RichText::new(format!("gen {generation} not swapped in: {why}"))
                                .small()
                                .color(REFUSAL_TEXT),
                        );
                        // New instances come from this library too, until the host loads the shell again.
                        ui.label(
                            RichText::new("restart the host to load it")
                                .small()
                                .color(REFUSAL_TEXT),
                        );
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use egui::epaint::{ClippedShape, Shape};
    use egui::{RawInput, Rect, pos2, vec2};

    use super::*;

    /// The texts drawn as `status` is shown in an editor of nothing else, from its second frame: egui sizes a new area
    /// unseen in its first.
    fn drawn(status: Option<&Status>) -> Vec<String> {
        let context = Context::default();
        let frame = || {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))),
                ..RawInput::default()
            };
            let mut output = context.run_ui(input, |ui| badge(ui.ctx(), status));
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            output
        };
        frame();
        let output = frame();
        let mut texts = Vec::new();
        let mut shapes: Vec<Shape> = output
            .shapes
            .into_iter()
            .map(|ClippedShape { shape, .. }| shape)
            .collect();
        while let Some(shape) = shapes.pop() {
            match shape {
                Shape::Text(text) => texts.push(text.galley.text().to_owned()),
                Shape::Vec(inner) => shapes.extend(inner),
                _ => {}
            }
        }
        texts
    }

    #[test]
    fn the_badge_shows_the_generation_and_the_last_refusal_and_nothing_without_a_shell() {
        assert!(drawn(None).is_empty(), "a release build shows nothing");
        let mut status = Status {
            generation: 3,
            told: Instant::now(),
            refused: None,
        };
        let texts = drawn(Some(&status));
        assert!(texts.iter().any(|text| text.contains("gen 3")), "{texts:?}");
        status.refused = Some((4, "a parameter changed".to_owned()));
        let texts = drawn(Some(&status));
        assert!(
            texts
                .iter()
                .any(|text| text.contains("gen 4") && text.contains("a parameter changed")),
            "{texts:?}"
        );
    }
}
