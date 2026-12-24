//! A message box, which the editor draws, as X11 has none: a window of its own over the host's, with the fonts, the
//! style and the zoom of the editor's window.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use baseview::WindowSettings;
use egui::{Context, Frame, Key, Margin, RawInput, Rect, RichText, Ui, Vec2, pos2, vec2};
use plugframe::{EditorContext, NoHost, Parameters};

use super::window::{self, Host};
use super::x11;
use crate::editor::editor;
use crate::window::{Besides, Kind, create, logical};

/// The widest a line of the message is, in points.
const WIDTH: f32 = 380.0;

/// Shows `message`, with `detail` under it, until the user closes it. One that does not open is logged.
pub(super) fn show(message: &str, detail: &str) {
    let look = window::front_egui();
    let zoom = look.as_ref().map_or(1.0, Context::zoom_factor);
    let style = move |egui: &Context| {
        if let Some(look) = &look {
            egui.set_fonts(look.fonts(|fonts| fonts.definitions().clone()));
            egui.set_global_style(look.global_style());
        }
    };
    let text = Text {
        message: message.to_owned(),
        detail: detail.to_owned(),
    };
    let size = {
        let egui = Context::default();
        style(&egui);
        text.measured(&egui)
    };
    let settings = WindowSettings::new()
        .with_title(message)
        .with_size(logical(size * zoom))
        .with_resizable(false);
    let closed = Rc::new(Cell::new(false));
    let content = editor(size, (), {
        let closed = Rc::clone(&closed);
        move |ui, (), _| {
            if text.lay_out(ui) || ui.input(|input| input.key_pressed(Key::Escape)) {
                closed.set(true);
            }
        }
    })
    .with_style(style)
    .with_zoom(zoom)
    .into_content();
    let context = EditorContext::new(Arc::new(Parameters::new(&[])), Rc::new(NoHost));
    let over = window::front();
    let Ok(opened) = create(
        settings,
        Host::new(),
        content,
        context,
        Kind::Standalone,
        Besides::default(),
        Rc::default(),
    ) else {
        // Logged as it did not open.
        return;
    };
    if let (Some(display), Some(own), Some(over)) = (x11::current(), opened.id(), over)
        && let Err(error) = display.keep_over(own, over)
    {
        log::warn!("the message may go behind the host's window: {error}");
    }
    if let Err(error) = opened.show() {
        log::error!("the message did not show: {error}");
        return;
    }
    window::wait_alone(Some(&opened), || opened.is_open() && !closed.get());
}

struct Text {
    message: String,
    detail: String,
}

impl Text {
    /// Lays the box out: whether the user closes it with its button.
    fn lay_out(&self, ui: &mut Ui) -> bool {
        Frame::new()
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_max_width(WIDTH);
                ui.label(RichText::new(&self.message).strong());
                if !self.detail.is_empty() {
                    ui.add_space(4.0);
                    ui.label(&self.detail);
                }
                ui.add_space(12.0);
                let button = ui.button("OK");
                if ui.memory(|memory| memory.focused().is_none()) {
                    button.request_focus();
                }
                button.clicked()
            })
            .inner
    }

    /// The box's size in points.
    fn measured(&self, egui: &Context) -> Vec2 {
        const TALLEST: f32 = 4096.0;
        let size = Cell::new(Vec2::ZERO);
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                pos2(0.0, 0.0),
                vec2(2.0 * WIDTH, TALLEST),
            )),
            ..RawInput::default()
        };
        let mut output = egui.run_ui(input, |ui| {
            let shown = ui.scope(|ui| self.lay_out(ui));
            size.set(shown.response.rect.size());
        });
        // No renderer takes the font atlas.
        output.textures_delta.clear();
        size.get().ceil()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_as_large_as_its_text_and_no_wider_than_a_line() {
        let measured = |detail: &str| {
            Text {
                message: "It did not save".to_owned(),
                detail: detail.to_owned(),
            }
            .measured(&Context::default())
        };
        let (short, long) = (measured(""), measured(&"a word and another ".repeat(30)));
        assert!(short.x < long.x && short.y < long.y, "{short} {long}");
        assert!(long.x <= WIDTH + 32.0, "{long}");
    }
}
