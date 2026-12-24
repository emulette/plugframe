//! Which of the keys the editor's view gets in a host are the editor's, and which are the host's.

use std::cell::{Cell, RefCell};

use egui::{KeyboardShortcut, Modifiers};
use keyboard_types::{Code, KeyState, KeyboardEvent};

use crate::input;

/// The keys the editor takes in the host's view, as its last frame said, which the window and the open editor share.
#[derive(Default)]
pub(crate) struct HostKeys {
    /// Every key (`Frame::take_keys`).
    all: Cell<bool>,
    /// These alone (`Frame::take_shortcut`).
    shortcuts: RefCell<Vec<KeyboardShortcut>>,
    /// A widget had the keyboard focus, and so every key.
    focused: Cell<bool>,
    /// The places of the keys held that were pressed as one of the shortcuts: their releases are the editor's too,
    /// though by then it may ask for nothing, or a modifier may be up.
    held: RefCell<Vec<Code>>,
    /// The host offers the editor a key: whether the editor took it so far.
    #[cfg(target_os = "macos")]
    offered: Cell<Option<bool>>,
}

impl HostKeys {
    /// Follows a frame that asked for every key if `all` and for `shortcuts`, a widget having the focus if `focused`.
    pub(crate) fn follow(&self, all: bool, shortcuts: Vec<KeyboardShortcut>, focused: bool) {
        self.all.set(all);
        self.shortcuts.replace(shortcuts);
        self.focused.set(focused);
    }

    /// Whether the last frame asked for keys, all or some, whatever has the focus.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn asked(&self) -> bool {
        self.all.get() || !self.shortcuts.borrow().is_empty()
    }

    /// Whether every key is the editor's, as the last frame said.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn takes_every(&self) -> bool {
        self.all.get() || self.focused.get()
    }

    /// Whether `event`, `modifiers` held, is the editor's, a widget having the focus now if `focused`; the host's
    /// otherwise.
    pub(crate) fn takes(
        &self,
        event: &KeyboardEvent,
        modifiers: &Modifiers,
        focused: bool,
    ) -> bool {
        let mut held = self.held.borrow_mut();
        let was_held = held.contains(&event.code);
        held.retain(|&code| code != event.code);
        let every = self.all.get() || focused;
        if event.state == KeyState::Up {
            return every || was_held;
        }
        let chosen = input::egui_key(&event.key, event.code, modifiers).is_some_and(|key| {
            self.shortcuts.borrow().iter().any(|shortcut| {
                shortcut.logical_key == key && modifiers.matches_logically(shortcut.modifiers)
            })
        });
        if chosen {
            held.push(event.code);
        }
        every || chosen
    }

    /// Has `pass` hand the editor's view the key the host offers, which says whether it did: whether the editor took
    /// the key.
    #[cfg(target_os = "macos")]
    pub(crate) fn offer(&self, pass: impl FnOnce() -> bool) -> bool {
        self.offered.set(Some(true));
        let passed = pass();
        self.offered.take() == Some(true) && passed
    }

    /// Notes that the editor does not take the key its view was handed: whether the host offered it, and so handles it
    /// itself once it is told, rather than from the view.
    #[cfg(target_os = "macos")]
    pub(crate) fn refuse_offered(&self) -> bool {
        let offered = self.offered.get().is_some();
        if offered {
            self.offered.set(Some(false));
        }
        offered
    }
}

#[cfg(test)]
mod tests {
    use keyboard_types::{Key, NamedKey};

    use super::*;

    const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, egui::Key::S);
    const CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, egui::Key::Escape);

    fn asking(all: bool, shortcuts: &[KeyboardShortcut]) -> HostKeys {
        let keys = HostKeys::default();
        keys.follow(all, shortcuts.to_vec(), false);
        keys
    }

    fn escape() -> (Key, Code) {
        (Key::Named(NamedKey::Escape), Code::Escape)
    }

    fn typed(text: &str, code: Code) -> (Key, Code) {
        (Key::Character(text.to_owned()), code)
    }

    fn pressed(keys: &HostKeys, (key, code): (Key, Code), modifiers: Modifiers) -> bool {
        keys.takes(&KeyboardEvent::key_down(key, code), &modifiers, false)
    }

    fn released(keys: &HostKeys, (key, code): (Key, Code)) -> bool {
        keys.takes(&KeyboardEvent::key_up(key, code), &Modifiers::NONE, false)
    }

    #[test]
    fn the_editor_takes_the_keys_it_chose_and_the_host_the_others() {
        let command = Modifiers {
            ctrl: cfg!(not(target_os = "macos")),
            mac_cmd: cfg!(target_os = "macos"),
            command: true,
            ..Modifiers::NONE
        };
        let space = || typed(" ", Code::Space);
        let s = || typed("s", Code::KeyS);
        let keys = asking(false, &[CLOSE, SAVE]);
        assert!(pressed(&keys, escape(), Modifiers::NONE));
        assert!(pressed(&keys, s(), command));
        assert!(
            !pressed(&keys, s(), Modifiers::NONE),
            "without its modifier"
        );
        assert!(!pressed(&keys, space(), Modifiers::NONE));
        assert!(!released(&keys, space()));

        for (all, taken) in [(false, false), (true, true)] {
            let keys = asking(all, &[]);
            assert_eq!(pressed(&keys, escape(), Modifiers::NONE), taken);
            assert_eq!(pressed(&keys, space(), Modifiers::NONE), taken);
        }
        // A widget with the focus has every key.
        let event = KeyboardEvent::key_down(Key::Character(" ".to_owned()), Code::Space);
        assert!(asking(false, &[CLOSE]).takes(&event, &Modifiers::NONE, true));
    }

    #[test]
    fn a_key_s_release_goes_where_its_press_went() {
        let keys = asking(false, &[CLOSE]);
        assert!(pressed(&keys, escape(), Modifiers::NONE));
        // The press closed what asked for the key.
        keys.follow(false, Vec::new(), false);
        assert!(released(&keys, escape()));
        assert!(!pressed(&keys, escape(), Modifiers::NONE));
        assert!(!released(&keys, escape()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_key_the_host_offers_is_taken_unless_the_view_refuses_it() {
        let keys = HostKeys::default();
        assert!(keys.offer(|| true));
        assert!(!keys.offer(|| keys.refuse_offered()));
        assert!(!keys.offer(|| false), "no view of the editor's had it");
        assert!(!keys.refuse_offered(), "a key AppKit gave the view");
    }
}
