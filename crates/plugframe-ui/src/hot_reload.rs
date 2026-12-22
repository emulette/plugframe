//! The badge an editor shows over itself as it runs from a hot reload shell: which generation of the plugin's library
//! it is, and the last build the shell did not swap in for it, with why. A release build has no shell and no badge.
//!
//! A click on it opens a menu that moves it to another corner, off what it covers, and makes it small, its generation
//! alone. A swap closes the editor and opens it from another library, whose egui remembers nothing of this one's: where
//! the badge goes is kept in a file, one for every plugin of the user.

use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, io};

use egui::{
    Align2, Area, Color32, Context, Frame, Id, Label, Margin, Order, Popup, RichText, Sense, Vec2,
    vec2,
};
use plugframe::support_folder;
use plugframe::wrapper::hot_reload::Status;

use crate::edges;

/// How long the badge stands out after the shell told the library its generation: as the editor of a new build opens.
const FRESH_FOR: Duration = Duration::from_millis(1500);
/// How often the editor draws again while the badge stands out, so that it stops standing out on time.
const FRESH_REPAINT: Duration = Duration::from_millis(100);
/// How often the editor draws again otherwise, to show a refusal about as soon as the shell's log has it.
const REFUSAL_REPAINT: Duration = Duration::from_millis(500);
/// How far the badge stays from the editor's edges, in points.
const INSET: f32 = 6.0;
/// How wide a refusal's text runs before it wraps, in points: room for the shell's longest reason in two lines.
const REFUSAL_WIDTH: f32 = 260.0;
/// The folder among the user's application data, and the file in it, that keep where the badge goes.
const FOLDER: &str = "plugframe";
const FILE: &str = "hot-reload-badge.txt";
/// The word the file has after the corner's for a small badge.
const SMALL: &str = "small";

/// The badge's background: dark enough for its text over an editor of any colors.
const FILL: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 190);
/// Its background as it stands out.
const FRESH_FILL: Color32 = Color32::from_rgb(30, 120, 60);
const TEXT: Color32 = Color32::from_rgb(235, 235, 235);
const REFUSAL_TEXT: Color32 = Color32::from_rgb(255, 180, 80);

/// The corner of the editor the badge is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    /// Its name in the menu.
    const fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomRight => "Bottom right",
        }
    }

    /// Its word in the file.
    const fn word(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
        }
    }

    /// Where the badge is anchored, and how far from there: at the bottom right, clear of the grip that resizes the
    /// editor.
    fn anchor(self) -> (Align2, Vec2) {
        match self {
            Self::TopLeft => (Align2::LEFT_TOP, vec2(INSET, INSET)),
            Self::TopRight => (Align2::RIGHT_TOP, vec2(-INSET, INSET)),
            Self::BottomLeft => (Align2::LEFT_BOTTOM, vec2(INSET, -INSET)),
            Self::BottomRight => (Align2::RIGHT_BOTTOM, vec2(-INSET - edges::GRIP, -INSET)),
        }
    }
}

/// Where the badge goes and how it shows, as the user chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    corner: Corner,
    small: bool,
}

impl Place {
    /// Where the badge goes until the user moves it, and where the file cannot be read.
    const FIRST: Self = Self {
        corner: Corner::TopRight,
        small: false,
    };

    /// The place `file` keeps.
    fn read(file: &Path) -> Option<Self> {
        let text = fs::read_to_string(file).ok()?;
        let mut words = text.split_whitespace();
        let corner = words.next()?;
        Some(Self {
            corner: Corner::ALL.into_iter().find(|each| each.word() == corner)?,
            small: words.next() == Some(SMALL),
        })
    }

    fn write(self, file: &Path) -> io::Result<()> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        let small = if self.small { SMALL } else { "" };
        fs::write(file, format!("{} {small}\n", self.corner.word()))
    }
}

/// Draws the badge over the editor `context` draws while a shell runs it; nothing for a build without one.
pub(crate) fn badge(context: &Context, status: Option<&Status>) {
    if let Some(status) = status {
        show(context, status, support_folder::path(FOLDER, FILE).ok());
    }
}

/// Draws the badge for `status`, where `file` says, which a choice in its menu changes.
fn show(context: &Context, status: &Status, file: Option<PathBuf>) {
    let fresh = status.told.elapsed() < FRESH_FOR;
    context.request_repaint_after(if fresh {
        FRESH_REPAINT
    } else {
        REFUSAL_REPAINT
    });
    let id = Id::unique("plugframe hot reload badge");
    let place = context
        .data(|data| data.get_temp::<Place>(id))
        .unwrap_or_else(|| {
            let read = file.as_deref().and_then(Place::read);
            let place = read.unwrap_or(Place::FIRST);
            context.data_mut(|data| data.insert_temp(id, place));
            place
        });
    let mut chosen = place;
    let (align, offset) = place.corner.anchor();
    Area::new(id)
        .order(Order::Foreground)
        .anchor(align, offset)
        .show(context, |ui| {
            let badge = Frame::NONE
                .fill(if fresh { FRESH_FILL } else { FILL })
                .corner_radius(4)
                .inner_margin(Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    let refused = status.refused.as_ref();
                    ui.set_max_width(REFUSAL_WIDTH);
                    let mut line = |text: String, color| {
                        let text = RichText::new(text).small().color(color);
                        ui.add(Label::new(text).selectable(false));
                    };
                    if place.small {
                        let color = refused.map_or(TEXT, |_| REFUSAL_TEXT);
                        line(status.generation.to_string(), color);
                        return;
                    }
                    line(format!("hot reload · gen {}", status.generation), TEXT);
                    let Some((generation, why)) = refused else {
                        return;
                    };
                    line(
                        format!("gen {generation} not swapped in: {why}"),
                        REFUSAL_TEXT,
                    );
                    // New instances come from this library too, until the host loads the shell again.
                    line("restart the host to load it".to_owned(), REFUSAL_TEXT);
                });
            // Without the keyboard focus, which Tab would otherwise give it among the editor's own widgets.
            let badge = badge.response.interact(Sense::CLICK);
            Popup::menu(&badge).show(|ui| {
                for corner in Corner::ALL {
                    if ui
                        .selectable_label(place.corner == corner, corner.label())
                        .clicked()
                    {
                        chosen.corner = corner;
                    }
                }
                ui.separator();
                if ui.selectable_label(place.small, "Small").clicked() {
                    chosen.small = !place.small;
                }
            });
        });
    if chosen != place {
        context.data_mut(|data| data.insert_temp(id, chosen));
        if let Some(Err(error)) = file.map(|file| chosen.write(&file)) {
            log::warn!("where the hot reload badge goes is not kept for the next editor: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use egui::epaint::{ClippedShape, Shape};
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2};

    use super::*;

    const EDITOR: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));

    /// A text drawn, where, and in which color.
    #[derive(Debug, Clone)]
    struct Drawn {
        text: String,
        rect: Rect,
        color: Color32,
    }

    /// An editor of nothing else than the badge, which `file` keeps the place of.
    struct Shown {
        context: Context,
        file: Option<PathBuf>,
    }

    impl Shown {
        fn new(file: Option<PathBuf>) -> Self {
            Self {
                context: Context::default(),
                file,
            }
        }

        fn frame(&self, status: &Status, events: Vec<Event>) -> Vec<Drawn> {
            let input = RawInput {
                screen_rect: Some(EDITOR),
                events,
                ..RawInput::default()
            };
            let mut output = self.context.run_ui(input, |ui| {
                show(ui.ctx(), status, self.file.clone());
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            let mut texts = Vec::new();
            let mut shapes: Vec<Shape> = output
                .shapes
                .into_iter()
                .map(|ClippedShape { shape, .. }| shape)
                .collect();
            while let Some(shape) = shapes.pop() {
                match shape {
                    Shape::Text(text) => texts.push(Drawn {
                        text: text.galley.text().to_owned(),
                        rect: text.galley.rect.translate(text.pos.to_vec2()),
                        color: text.galley.job.sections[0].format.color,
                    }),
                    Shape::Vec(inner) => shapes.extend(inner),
                    _ => {}
                }
            }
            texts
        }

        /// The texts drawn from the second frame: egui sizes a new area unseen in its first.
        fn texts(&self, status: &Status) -> Vec<Drawn> {
            self.frame(status, Vec::new());
            self.frame(status, Vec::new())
        }

        /// Clicks the text that starts with `text`.
        fn click(&self, status: &Status, text: &str) {
            let texts = self.texts(status);
            let at = found(&texts, text).rect.center();
            let button = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(status, vec![Event::PointerMoved(at), button(true)]);
            self.frame(status, vec![button(false)]);
            self.frame(status, vec![Event::PointerMoved(Pos2::new(200.0, 150.0))]);
        }
    }

    fn found<'a>(texts: &'a [Drawn], text: &str) -> &'a Drawn {
        texts
            .iter()
            .find(|drawn| drawn.text.starts_with(text))
            .unwrap_or_else(|| panic!("no {text} in {texts:?}"))
    }

    fn status() -> Status {
        Status {
            generation: 3,
            told: Instant::now(),
            refused: None,
        }
    }

    #[test]
    fn the_badge_shows_the_generation_and_the_last_refusal_and_nothing_without_a_shell() {
        let context = Context::default();
        let mut output = context.run_ui(RawInput::default(), |ui| badge(ui.ctx(), None));
        output.textures_delta.clear();
        assert!(output.shapes.is_empty(), "a release build shows nothing");
        let mut status = status();
        let texts = Shown::new(None).texts(&status);
        assert!(found(&texts, "hot reload").text.contains("gen 3"));
        status.refused = Some((4, "a parameter changed".to_owned()));
        let texts = Shown::new(None).texts(&status);
        assert!(
            found(&texts, "gen 4").text.contains("a parameter changed"),
            "{texts:?}"
        );
    }

    #[test]
    fn the_badge_goes_where_its_menu_says_and_the_next_editor_s_too() {
        let folder = std::env::temp_dir().join(format!("plugframe-badge-{}", std::process::id()));
        let file = folder.join("kept").join(FILE);
        let mut status = status();
        let editor = Shown::new(Some(file.clone()));
        for corner in Corner::ALL {
            editor.click(&status, "hot reload");
            editor.click(&status, corner.label());
            // The menu is closed again, and the badge is in the corner, clear of the grip.
            for shown in [&editor, &Shown::new(Some(file.clone()))] {
                let texts = shown.texts(&status);
                assert_eq!(texts.len(), 1, "{texts:?}");
                let rect = texts[0].rect;
                let (align, _) = corner.anchor();
                let near = align.pos_in_rect(&EDITOR);
                assert!(
                    Corner::ALL.into_iter().all(|other| {
                        let far = other.anchor().0.pos_in_rect(&EDITOR);
                        near.distance(rect.center()) <= far.distance(rect.center())
                    }),
                    "{corner:?}: {rect:?}"
                );
                let grip = Rect::from_min_max(EDITOR.max - Vec2::splat(edges::GRIP), EDITOR.max);
                assert!(!rect.intersects(grip), "{corner:?}: {rect:?}");
            }
        }
        editor.click(&status, "hot reload");
        editor.click(&status, "Small");
        let next = Shown::new(Some(file.clone()));
        let plain = found(&next.texts(&status), "3").color;
        status.refused = Some((4, "a parameter changed".to_owned()));
        let texts = next.texts(&status);
        assert_eq!(texts.len(), 1, "a small badge is its number: {texts:?}");
        assert_ne!(texts[0].color, plain, "a refusal shows in its color");
        next.click(&status, "3");
        next.click(&status, "Small");
        found(&next.texts(&status), "hot reload");

        fs::write(&file, "nowhere").expect("the test's folder takes a file");
        found(&Shown::new(Some(file)).texts(&status), "hot reload");
        fs::remove_dir_all(folder).expect("the test's folder goes");
    }
}
