//! What a drag of files out of the editor is on every system: the files that go, and the end of the press it starts from.

use std::cell::Cell;
use std::path::PathBuf;

use baseview::{MouseButton, MouseEvent};
use egui::{Context, Event, Modifiers, PointerButton, Pos2};

use crate::errors::NotDragged;

/// Those of `files` a drag can take, which are there by absolute paths; the others are logged.
pub(crate) fn there(files: Vec<PathBuf>) -> Vec<PathBuf> {
    files
        .into_iter()
        .filter_map(|file| {
            checked(file)
                .inspect_err(|error| log::warn!("{error}"))
                .ok()
        })
        .collect()
}

fn checked(file: PathBuf) -> Result<PathBuf, NotDragged> {
    if !file.is_absolute() {
        return Err(NotDragged::Relative(file));
    }
    if !file.exists() {
        return Err(NotDragged::Missing(file));
    }
    Ok(file)
}

/// What `egui` gets as its press ends without the system's word of it: the release of each button it has held, at `at`,
/// and the pointer gone.
pub(crate) fn releases(egui: &Context, at: Pos2, modifiers: Modifiers) -> Vec<Event> {
    let buttons = [
        PointerButton::Primary,
        PointerButton::Secondary,
        PointerButton::Middle,
        PointerButton::Extra1,
        PointerButton::Extra2,
    ];
    let mut events: Vec<Event> = egui.input(|input| {
        buttons
            .into_iter()
            .filter(|&button| input.pointer.button_down(button))
            .map(|button| Event::PointerButton {
                pos: at,
                button,
                pressed: false,
                modifiers,
            })
            .collect()
    });
    events.push(Event::PointerGone);
    events
}

/// Whether the window ended the press of the primary button itself, as a drag of files took it, so that what the system
/// still tells of that press, where it does, is not taken again.
#[derive(Default)]
pub(crate) struct EndedPress(Cell<bool>);

impl EndedPress {
    pub(crate) fn end(&self) {
        self.0.set(true);
    }

    /// Whether `event` belongs to the press ended, and is not for the window: its release, and on X11, which goes on
    /// giving the window the pointer it was pressed in, the moves before it.
    pub(crate) fn takes(&self, event: &MouseEvent) -> bool {
        match event {
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                ..
            } => self.0.take(),
            // A press anew: the release of the one ended went to the system.
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                ..
            } => {
                self.0.set(false);
                false
            }
            MouseEvent::CursorMoved { .. } => cfg!(target_os = "linux") && self.0.get(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use egui::{RawInput, pos2};
    use keyboard_types::Modifiers as Held;

    use super::*;

    #[test]
    fn a_file_is_dragged_by_the_absolute_path_it_is_at() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
        let file = folder.join("Cargo.toml");
        assert_eq!(checked(file.clone()), Ok(file));
        let relative = PathBuf::from("Cargo.toml");
        assert_eq!(
            checked(relative.clone()),
            Err(NotDragged::Relative(relative))
        );
        let missing = folder.join("missing");
        assert_eq!(checked(missing.clone()), Err(NotDragged::Missing(missing)));
    }

    #[test]
    fn a_press_ended_leaves_egui_no_button_held_and_no_pointer() {
        let egui = Context::default();
        let run = |events: Vec<Event>| {
            let input = RawInput {
                events,
                ..RawInput::default()
            };
            let mut output = egui.run_ui(input, |_| {});
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            egui.input(|input| (input.pointer.any_down(), input.pointer.latest_pos()))
        };
        let at = pos2(10.0, 10.0);
        let press = |button| Event::PointerButton {
            pos: at,
            button,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        let held = run(vec![
            press(PointerButton::Primary),
            press(PointerButton::Middle),
        ]);
        assert_eq!(held, (true, Some(at)));
        assert_eq!(run(releases(&egui, at, Modifiers::NONE)), (false, None));
    }

    #[test]
    fn the_release_of_a_press_ended_is_taken_once_and_a_new_press_s_is_not() {
        let press = |button| MouseEvent::ButtonPressed {
            button,
            modifiers: Held::empty(),
        };
        let release = |button| MouseEvent::ButtonReleased {
            button,
            modifiers: Held::empty(),
        };
        let ended = EndedPress::default();
        assert!(!ended.takes(&release(MouseButton::Left)));

        ended.end();
        assert!(!ended.takes(&release(MouseButton::Right)));
        assert!(ended.takes(&release(MouseButton::Left)));
        assert!(!ended.takes(&release(MouseButton::Left)));

        ended.end();
        assert!(!ended.takes(&press(MouseButton::Left)));
        assert!(!ended.takes(&release(MouseButton::Left)));
    }
}
