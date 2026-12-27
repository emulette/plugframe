//! A piano's keyboard.

use std::ops::RangeInclusive;

use egui::{
    Align2, Color32, Event, PointerButton, Pos2, Rect, Response, Sense, Stroke, StrokeKind,
    TextStyle, Ui, Vec2, lerp, pos2, vec2,
};
use plugframe::text;

/// The highest key MIDI has.
const LAST_KEY: u8 = 127;
/// The keys of an octave, from a C, and the white ones.
const OCTAVE: u8 = 12;
const OCTAVE_WHITES: u8 = 7;
/// How many white keys an octave has below each of its keys.
const WHITES_BELOW: [u8; OCTAVE as usize] = [0, 1, 1, 2, 2, 3, 4, 4, 5, 5, 6, 6];

/// A white key's size by default, in points.
const WHITE: Vec2 = vec2(16.0, 64.0);
/// A black key's width and length, of a white one's, about as on a piano.
const BLACK: Vec2 = vec2(0.6, 0.62);

/// The velocity of a press at a key's top, which still sounds, and at its end.
const LEAST_VELOCITY: f32 = 0.2;
const MOST_VELOCITY: f32 = 1.0;

/// The keys' colours, a piano's in the light and the dark style alike.
const WHITE_KEY: Color32 = Color32::from_gray(240);
const BLACK_KEY: Color32 = Color32::from_gray(30);
const EDGE: Color32 = Color32::from_gray(110);

/// A piano's keyboard, played with the pointer: a press starts a note, louder the further down the key it is, a
/// movement with the button down goes from key to key, and leaving the keyboard ends the note, as the release does.
///
/// The C keys have their names where there is room, middle C being C3 (`plugframe::text::note`). A key's number is
/// MIDI's; the channel is the plugin's to choose.
///
/// What is played goes to the processor by the plugin's own means, as a queue, and `held` says which notes sound, as
/// the processor tells the editor; that it changed is the editor's to notice, with `EguiEditor::redraw_when`. A
/// keyboard that is drawn no more amid a press, as its window closes, gives no release: the processor ends the notes it
/// was given here as the editor closes (`Block::editor_open`) and where a block starts over (`Block::starts_over`).
/// A CLAP host may let a silent instrument sleep, and a note played here then waits until the host wakes it for
/// something else: an instrument whose `Plugin::tail` is `Tail::Infinite` stays awake.
///
/// ```
/// use plugframe::ring::{QueueReader, QueueWriter, queue};
/// use plugframe::{Message, Note};
/// use plugframe_ui::egui::Ui;
/// use plugframe_ui::widgets::{KeyPlayed, Keyboard};
///
/// /// In the editor's update. `Plugin::processor` makes the queue, `queue(256)`, and `sounding` is a bit for each key,
/// /// which the processor sets.
/// fn keys(ui: &mut Ui, played: &mut QueueWriter<KeyPlayed>, sounding: u128) {
///     let keyboard = Keyboard::new(48..=72).show(ui, |key| sounding >> key & 1 == 1);
///     for key in keyboard.played {
///         played.push(key);
///     }
/// }
///
/// /// In the processor, before it takes the block's events.
/// fn take(played: &mut QueueReader<KeyPlayed>, mut play: impl FnMut(Message<'_>)) {
///     while let Some(KeyPlayed { key, velocity, .. }) = played.pop() {
///         play(match velocity {
///             Some(velocity) => Message::NoteOn(Note::new(0, key, velocity)),
///             None => Message::NoteOff(Note::new(0, key, 0.0)),
///         });
///     }
/// }
/// ```
#[must_use = "a keyboard is drawn with `show`"]
#[derive(Debug, Clone)]
pub struct Keyboard {
    keys: RangeInclusive<u8>,
    size: Option<Vec2>,
}

/// What `Keyboard::show` gives.
#[non_exhaustive]
#[derive(Debug)]
pub struct KeyboardResponse {
    /// The keyboard's response, changed where a key was played.
    pub response: Response,
    /// The keys pressed and released in the frame, in their order: one the pointer left is released before the one it
    /// came to is pressed.
    pub played: Vec<KeyPlayed>,
}

/// A key pressed or released on a `Keyboard`. The default, a release of key 0, is what an empty queue is filled with.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct KeyPlayed {
    /// The key, 0 to 127.
    pub key: u8,
    /// How hard it was pressed, from 0.2 at its top to 1 at its end; `None` as it is released.
    pub velocity: Option<f32>,
}

impl Keyboard {
    /// A keyboard from the first of `keys` to the last, each widened to the white key beside it if it is a black one.
    /// Keys past MIDI's 127 are left out.
    pub fn new(keys: RangeInclusive<u8>) -> Self {
        Self { keys, size: None }
    }

    /// The keyboard, `size` points large; by default a white key is 16 by 64.
    pub fn with_size(mut self, size: Vec2) -> Self {
        self.size = Some(size);
        self
    }

    /// Draws the keyboard in `ui`, the keys for which `held` is true shown as pressed, and gives what was played on it.
    pub fn show(self, ui: &mut Ui, held: impl Fn(u8) -> bool) -> KeyboardResponse {
        let ends = ends(&self.keys);
        let size = self.size.unwrap_or_else(|| {
            let whites = ends.map_or(0, |(first, last)| whites(first, last));
            WHITE * vec2(f32::from(whites), 1.0)
        });
        // It takes no focus, which it would do nothing with and keep the host's keys from it.
        let (rect, mut response) = ui.allocate_exact_size(size, Sense::DRAG);
        let mut played = Vec::new();
        let Some((first, last)) = ends else {
            return KeyboardResponse { response, played };
        };
        let keys = Keys { first, last, rect };

        let id = response.id.with("plugframe.keyboard");
        // A drag that leaves the keyboard can come back while the button is still down.
        let before: (bool, Option<u8>) = ui.data(|data| data.get_temp(id)).unwrap_or_default();
        let (mut playing, mut now) = before;
        // A release clears the response's drag flag even when another press follows in the same frame.
        let dragging = response.enabled() && ui.ctx().is_being_dragged(response.id);
        ui.input(|input| {
            let mut play = |pos: Option<Pos2>| {
                let pressed = pos.and_then(|pos| keys.at(pos));
                let next = pressed.map(|(key, _)| key);
                if now != next {
                    played.extend(now.map(released));
                    played.extend(pressed.map(|(key, velocity)| KeyPlayed {
                        key,
                        velocity: Some(velocity),
                    }));
                    now = next;
                }
            };
            // A whole tap can fit between frames, as can another press on the very same key.
            for event in &input.events {
                match *event {
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        ..
                    } => {
                        playing = pressed
                            && (response.hovered() || dragging)
                            && response.interact_rect.contains(pos);
                        play(playing.then_some(pos));
                    }
                    Event::PointerMoved(pos) if playing => play(Some(pos)),
                    _ => {}
                }
            }
            // A drag can end without a release, as when egui cancels it with Escape.
            playing &= dragging && input.pointer.button_down(PointerButton::Primary);
            play(input.pointer.interact_pos().filter(|_| playing));
        });
        if before != (playing, now) {
            ui.data_mut(|data| data.insert_temp(id, (playing, now)));
        }
        if !played.is_empty() {
            response.mark_changed();
        }
        if ui.is_rect_visible(rect) {
            keys.draw(ui, |key| now == Some(key) || held(key));
        }
        KeyboardResponse { response, played }
    }
}

/// The release of `key`.
fn released(key: u8) -> KeyPlayed {
    KeyPlayed {
        key,
        velocity: None,
    }
}

/// Whether `key` is a black one.
fn is_black(key: u8) -> bool {
    matches!(key % OCTAVE, 1 | 3 | 6 | 8 | 10)
}

/// How many white keys are below `key`, from MIDI's first.
fn whites_below(key: u8) -> u8 {
    key / OCTAVE * OCTAVE_WHITES + WHITES_BELOW[usize::from(key % OCTAVE)]
}

/// How many white keys there are from `first` to `last`, both white.
fn whites(first: u8, last: u8) -> u8 {
    whites_below(last) - whites_below(first) + 1
}

/// The white keys a keyboard of `keys` goes from and to; none for no key.
fn ends(keys: &RangeInclusive<u8>) -> Option<(u8, u8)> {
    let (first, last) = (*keys.start(), (*keys.end()).min(LAST_KEY));
    // MIDI's first key and its last are white.
    (first <= last).then(|| {
        (
            first - u8::from(is_black(first)),
            last + u8::from(is_black(last)),
        )
    })
}

/// The keys from `first` to `last`, both white, over `rect`.
struct Keys {
    first: u8,
    last: u8,
    rect: Rect,
}

impl Keys {
    /// The black keys, or the white ones.
    fn of(&self, black: bool) -> impl Iterator<Item = u8> {
        (self.first..=self.last).filter(move |&key| is_black(key) == black)
    }

    /// Where `key` is: a black one over the edge of the two white ones beside it.
    fn place(&self, key: u8) -> Rect {
        let width = self.rect.width() / f32::from(whites(self.first, self.last));
        let below = f32::from(whites_below(key) - whites_below(self.first));
        let left = self.rect.left() + below * width;
        if is_black(key) {
            let size = vec2(width, self.rect.height()) * BLACK;
            Rect::from_min_size(pos2(left - size.x / 2.0, self.rect.top()), size)
        } else {
            Rect::from_min_size(pos2(left, self.rect.top()), vec2(width, self.rect.height()))
        }
    }

    /// The key at `pos`, a black one over the white ones, and how hard a press there is.
    fn at(&self, pos: Pos2) -> Option<(u8, f32)> {
        if !self.rect.contains(pos) {
            return None;
        }
        let (key, place) = self
            .of(true)
            .chain(self.of(false))
            .map(|key| (key, self.place(key)))
            .find(|(_, place)| place.contains(pos))?;
        let down = ((pos.y - place.top()) / place.height()).clamp(0.0, 1.0);
        Some((key, lerp(LEAST_VELOCITY..=MOST_VELOCITY, down)))
    }

    /// Draws the keys, those for which `pressed` is true in the style's colour for what is selected.
    fn draw(&self, ui: &Ui, pressed: impl Fn(u8) -> bool) {
        let painter = ui.painter_at(self.rect);
        let selected = ui.visuals().selection.bg_fill;
        let edge = Stroke::new(1.0, EDGE);
        for black in [false, true] {
            for key in self.of(black) {
                let place = self.place(key);
                let fill = match (pressed(key), black) {
                    (true, _) => selected,
                    (false, true) => BLACK_KEY,
                    (false, false) => WHITE_KEY,
                };
                painter.rect(place, 0.0, fill, edge, StrokeKind::Inside);
                if key % OCTAVE != 0 {
                    continue;
                }
                let font = TextStyle::Small.resolve(ui.style());
                let name = painter.layout_no_wrap(text::note(f64::from(key)), font, BLACK_KEY);
                let room = place.shrink(1.0);
                let at = Align2::CENTER_BOTTOM.anchor_size(room.center_bottom(), name.size());
                if room.contains_rect(at) {
                    painter.galley(at.min, name, BLACK_KEY);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use egui::{Context, Modifiers, RawInput};

    use super::*;

    const SIZE: Vec2 = vec2(150.0, 100.0);

    /// The keys pressed, with whether they are, by each of `frames`' events on a keyboard of `keys`.
    fn play(keys: RangeInclusive<u8>, frames: &[Vec<Event>]) -> Vec<Vec<(u8, bool)>> {
        let egui = Context::default();
        let run = |events: Vec<Event>| {
            let input = RawInput {
                events,
                ..RawInput::default()
            };
            let played = Cell::new(Vec::new());
            let mut output = egui.run_ui(input, |ui| {
                let keyboard = Keyboard::new(keys.clone()).with_size(SIZE);
                let shown = ui.put(Rect::from_min_size(Pos2::ZERO, SIZE), |ui: &mut Ui| {
                    let shown = keyboard.show(ui, |_| false);
                    played.set(shown.played);
                    shown.response
                });
                assert_eq!(shown.rect.min, Pos2::ZERO);
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            let played = played.into_inner().into_iter();
            played
                .map(|played| (played.key, played.velocity.is_some()))
                .collect()
        };
        run(Vec::new());
        frames.iter().cloned().map(run).collect()
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn a_place_is_the_key_there_a_black_one_over_the_white_ones() {
        let rect = Rect::from_min_size(Pos2::ZERO, SIZE);
        let of = |keys| ends(&keys).map(|(first, last)| Keys { first, last, rect });
        // Middle C to the E above it: three white keys, each 50 wide.
        let keys = of(60..=64).unwrap();
        let at = |x, y| keys.at(pos2(x, y)).map(|(key, _)| key);
        assert_eq!([at(25.0, 90.0), at(75.0, 90.0)], [Some(60), Some(62)]);
        assert_eq!([at(50.0, 10.0), at(100.0, 10.0)], [Some(61), Some(63)]);
        assert_eq!([at(49.0, 90.0), at(51.0, 90.0)], [Some(60), Some(62)]);
        assert_eq!([at(150.0, 90.0), at(151.0, 90.0)], [Some(64), None]);

        // Every key has a place of its own.
        let all = of(0..=u8::MAX).unwrap();
        assert_eq!((all.first, all.last), (0, 127));
        for key in 0..=127 {
            let end = all.place(key).center_bottom() - vec2(0.0, 1.0);
            assert_eq!(all.at(end).map(|(key, _)| key), Some(key));
        }
        // Black ends are widened to the white keys beside them; past MIDI's last there is none.
        let widened = of(61..=66).unwrap();
        assert_eq!((widened.first, widened.last), (60, 67));
        assert!(of(128..=140).is_none());
    }

    #[test]
    fn a_press_is_harder_further_down_its_own_key() {
        let rect = Rect::from_min_size(Pos2::ZERO, SIZE);
        let keys = Keys {
            first: 60,
            last: 64,
            rect,
        };
        for key in [60, 61] {
            let place = keys.place(key);
            let hard = |pos| keys.at(pos).unwrap().1;
            let [top, end] = [place.center_top(), place.center_bottom()];
            // The white key's top is under the black one's, but for its left edge.
            let top = if is_black(key) { top } else { place.left_top() };
            assert_eq!(hard(top), LEAST_VELOCITY);
            assert!(hard(end - vec2(0.0, 0.01)) > 0.99);
        }
    }

    #[test]
    fn a_pressed_pointer_goes_from_key_to_key_and_leaving_releases() {
        let [c, d] = [pos2(25.0, 90.0), pos2(75.0, 90.0)];
        let away = pos2(75.0, 300.0);
        let to = |pos| vec![Event::PointerMoved(pos)];
        let played = play(
            60..=64,
            &[
                to(c),
                vec![button(c, true)],
                to(c + vec2(5.0, 0.0)),
                to(d),
                to(away),
                to(d),
                vec![button(d, false)],
                to(c),
            ],
        );
        let expected: [&[(u8, bool)]; 8] = [
            &[],
            &[(60, true)],
            &[],
            &[(60, false), (62, true)],
            &[(62, false)],
            &[(62, true)],
            &[(62, false)],
            &[],
        ];
        assert_eq!(played, expected);
    }

    #[test]
    fn a_tap_within_a_frame_is_a_press_and_a_release() {
        let [c, d] = [pos2(25.0, 90.0), pos2(75.0, 90.0)];
        let tap = vec![button(c, true), button(c, false)];
        let twice = vec![
            button(c, true),
            button(c, false),
            Event::PointerMoved(d),
            button(d, true),
            button(d, false),
        ];
        let played = play(
            60..=64,
            &[
                vec![Event::PointerMoved(c)],
                tap,
                twice,
                vec![button(d, true)],
                vec![button(d, false), button(d, true)],
                vec![button(d, false)],
            ],
        );
        assert_eq!(played[1], [(60, true), (60, false)]);
        assert_eq!(
            played[2],
            [(60, true), (60, false), (62, true), (62, false)]
        );
        assert_eq!(played[3], [(62, true)]);
        assert_eq!(played[4], [(62, false), (62, true)]);
        assert_eq!(played[5], [(62, false)]);
    }
}
