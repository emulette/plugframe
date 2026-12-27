//! The editor in a host's X11 window, worked as a user does. The tests need an X11 display, as `xvfb-run` gives, whose
//! pointer and keys they work, and no session bus (`DBUS_SESSION_BUS_ADDRESS=disabled:`), over which the desktop's input
//! method would take the keys.

#![cfg(target_os = "linux")]

mod host;

use std::cell::{Cell, RefCell};
use std::env;
use std::process::Command;
use std::rc::Rc;

use plugframe::testing::HostEdit;
use plugframe::{Param, Parameter, Range};
use plugframe_ui::egui::{self, KeyboardShortcut, Modifiers, vec2};
use plugframe_ui::{Item, editor, widgets};

use host::Host;

const GAIN: Param<f64> = Param::new(&LIST, 0);
/// The X11 keycodes of the keys a test strikes.
const A: u8 = 38;
const C: u8 = 54;
const V: u8 = 55;
const CONTROL: u8 = 37;
const ESCAPE: u8 = 9;
const DOWN: u8 = 116;
const ENTER: u8 = 36;

const LIST: [Parameter; 1] = [Parameter::new(
    "gain",
    "Gain",
    Range::Linear { min: 0.0, max: 1.0 },
    0.5,
)];

#[test]
fn a_dragged_slider_edits_its_parameter_on_the_main_thread() {
    let host = Host::new(&LIST);
    let open = host.open(editor(vec2(200.0, 100.0), (), |ui, (), frame| {
        widgets::slider(ui, frame, GAIN);
    }));
    host.press((20, 16));
    host.drag_to((90, 16));
    host.release((90, 16));
    host.until(&*open, || host.edits().last() == Some(&HostEdit::End(0)));

    let edits = host.edits();
    assert_eq!(edits.first(), Some(&HostEdit::Begin(0)));
    let set: Vec<f64> = edits
        .iter()
        .filter_map(|edit| match edit {
            HostEdit::Perform(0, value) => Some(*value),
            _ => None,
        })
        .collect();
    assert_eq!(set.last().copied(), Some(host.value(0)));
    assert!(host.value(0) > 0.7, "{edits:?}");
}

/// The window's thread may run code of OpenGL's as it ends, after the window closed.
#[test]
fn opengl_stays_loaded_as_the_editor_closes() {
    let host = Host::new(&LIST);
    let open = host.open(editor(vec2(200.0, 100.0), (), |_, (), _| {}));
    drop(open);
    // SAFETY: the name ends in a null, and nothing is loaded that is not.
    let loaded =
        unsafe { libc::dlopen(c"libEGL.so.1".as_ptr(), libc::RTLD_LAZY | libc::RTLD_NOLOAD) };
    assert!(!loaded.is_null());
}

/// As in a host started from a terminal on a Wayland desktop. The test runs itself again with the variable set, which
/// this process, whose other tests run meanwhile, is not to have.
#[test]
fn an_editor_opens_where_the_environment_names_another_egl_platform() {
    const NAME: &str = "an_editor_opens_where_the_environment_names_another_egl_platform";
    const VARIABLE: &str = "EGL_PLATFORM";
    const PLATFORM: &str = "wayland";
    if env::var_os(VARIABLE).is_none_or(|platform| platform != PLATFORM) {
        // Keeps the display's pointer and keys from the other tests meanwhile.
        let _host = Host::new(&LIST);
        let status = Command::new(env::current_exe().expect("the test knows its program"))
            .args(["--exact", NAME])
            .env(VARIABLE, PLATFORM)
            .status()
            .expect("the test runs again");
        assert!(status.success(), "{status}");
        return;
    }
    let host = Host::new(&LIST);
    let open = host.open(editor(vec2(200.0, 100.0), (), |_, (), _| {}));
    assert_eq!(host.editor_size(), (200, 100));
    // The host's own windows may be Wayland's.
    assert_eq!(env::var_os(VARIABLE).as_deref(), Some(PLATFORM.as_ref()));
    drop(open);
    // SAFETY: ends the process. The libraries' exit handlers are left out, as libEGL's now and then finds the heap
    // corrupted when a process ends right after its editor closed, which is not what this test is about.
    unsafe { libc::_exit(0) };
}

#[test]
fn a_size_the_editor_asks_for_is_the_host_s_to_give() {
    for agrees in [true, false] {
        let host = Host::new(&LIST);
        host.agrees_to_resize(agrees);
        let open = host.open(editor(vec2(200.0, 100.0), false, |_, asked, frame| {
            if !std::mem::replace(asked, true) {
                frame.resize(vec2(300.0, 150.0));
            }
        }));
        host.until(&*open, || {
            host.edits().contains(&HostEdit::Resize(300.0, 150.0))
        });
        let size = if agrees { (300, 150) } else { (200, 100) };
        host.until(&*open, || host.editor_size() == size);
    }
}

#[test]
fn the_editor_draws_at_the_host_s_scale() {
    let host = Host::new(&LIST);
    let open = host.open_at(
        Some(2.0),
        editor(vec2(200.0, 100.0), (), |ui, (), frame| {
            widgets::slider(ui, frame, GAIN);
        }),
    );
    assert_eq!(host.editor_size(), (400, 200));
    // Where the slider is only at twice its size.
    host.press((160, 32));
    host.release((160, 32));
    host.until(&*open, || host.edits().last() == Some(&HostEdit::End(0)));
    assert!(host.value(0) > 0.6, "{:?}", host.edits());

    open.set_scale(1.0).expect("the editor takes a scale");
    host.until(&*open, || host.editor_size() == (200, 100));
}

#[test]
fn a_key_the_editor_does_not_take_goes_to_the_host() {
    let host = Host::new(&LIST);
    let open = host.open(editor(vec2(200.0, 100.0), (), |ui, (), frame| {
        widgets::slider(ui, frame, GAIN);
    }));
    host.take_keys();
    // X11 gives the window the pointer is over the keys of the one around it.
    host.point((100, 80));
    host.strike(A);
    let reached = RefCell::new(Vec::new());
    host.until(&*open, || {
        reached.borrow_mut().extend(host.keys());
        *reached.borrow() == [A]
    });
}

#[test]
fn a_shortcut_the_editor_asks_for_is_its_own_and_the_other_keys_go_to_the_host() {
    const CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, egui::Key::Escape);
    let host = Host::new(&LIST);
    let closed = Rc::new(Cell::new(false));
    let seen = Rc::clone(&closed);
    let open = host.open(editor(vec2(200.0, 100.0), (), move |ui, (), frame| {
        frame.take_shortcut(CLOSE);
        if ui.input_mut(|input| input.consume_shortcut(&CLOSE)) {
            seen.set(true);
        }
    }));
    host.until(&*open, || !host.has_keys());
    host.strike(A);
    host.strike(ESCAPE);
    let reached = RefCell::new(Vec::new());
    host.until(&*open, || {
        reached.borrow_mut().extend(host.keys());
        closed.get() && !reached.borrow().is_empty()
    });
    assert_eq!(*reached.borrow(), [A]);
}

/// An editor of one field, whose text is in the cell given back.
fn field() -> (plugframe_ui::EguiEditor<()>, Rc<RefCell<String>>) {
    let text = Rc::new(RefCell::new(String::new()));
    let shown = Rc::clone(&text);
    let editor = editor(vec2(200.0, 100.0), (), move |ui, (), _| {
        ui.text_edit_singleline(&mut *shown.borrow_mut());
    });
    (editor, text)
}

#[test]
fn a_field_clicked_takes_the_keys_until_the_host_s_window_does() {
    let host = Host::new(&LIST);
    let (editor, text) = field();
    let open = host.open(editor);
    host.take_keys();
    host.point((60, 12));
    host.click();
    host.until(&*open, || !host.has_keys());
    host.strike(A);
    host.until(&*open, || *text.borrow() == "a");
    assert_eq!(host.keys(), []);

    host.take_keys();
    host.strike(A);
    let reached = RefCell::new(Vec::new());
    host.until(&*open, || {
        reached.borrow_mut().extend(host.keys());
        *reached.borrow() == [A]
    });
    assert_eq!(*text.borrow(), "a");
}

#[test]
fn a_text_copied_is_pasted() {
    let host = Host::new(&LIST);
    let (editor, text) = field();
    let open = host.open(editor);
    host.take_keys();
    host.point((60, 12));
    host.click();
    host.until(&*open, || !host.has_keys());
    host.strike(A);
    host.until(&*open, || *text.borrow() == "a");
    // Select all, and copy; the first text pasted takes the place of what is selected.
    host.strike_with(CONTROL, A);
    host.strike_with(CONTROL, C);
    host.until(&*open, || host.has_copied());
    host.strike_with(CONTROL, V);
    host.strike_with(CONTROL, V);
    host.until(&*open, || *text.borrow() == "aa");
}

/// Opens an editor whose button opens a menu, and its menu: the choice made is in the cell given back.
fn with_menu(host: &Host) -> (Box<dyn plugframe::OpenEditor>, Rc<Cell<Option<char>>>) {
    let chosen = Rc::new(Cell::new(None));
    let choice = Rc::clone(&chosen);
    let open = host.open(editor(vec2(200.0, 100.0), (), move |ui, (), frame| {
        let button = ui.add_sized(vec2(100.0, 24.0), egui::Button::new("Menu"));
        if button.clicked() {
            let choice = Rc::clone(&choice);
            let items = vec![
                Item::Note("Which".to_owned()),
                Item::choice("a", false, 'a'),
                Item::choice("b", true, 'b'),
            ];
            frame.menu(button.rect, items, move |chosen, (), _| {
                choice.set(Some(chosen));
            });
        }
    }));
    host.point((50, 12));
    host.click();
    host.until(&*open, || host.popups().len() == 1);
    (open, chosen)
}

#[test]
fn an_item_clicked_in_a_menu_is_chosen_and_closes_it() {
    let host = Host::new(&LIST);
    let (open, chosen) = with_menu(&host);
    let (_, menu) = host.popups()[0];
    host.point((menu.x + 40, menu.y + menu.height as i16 - 14));
    host.click();
    host.until(&*open, || {
        chosen.get() == Some('b') && host.popups().is_empty()
    });
}

#[test]
fn an_item_is_chosen_with_the_arrow_keys_and_enter() {
    let host = Host::new(&LIST);
    let (open, chosen) = with_menu(&host);
    host.strike(DOWN);
    host.strike(DOWN);
    host.strike(ENTER);
    host.until(&*open, || {
        chosen.get() == Some('b') && host.popups().is_empty()
    });
}

#[test]
fn a_menu_opened_while_a_field_has_the_keys_takes_them_from_it_and_the_host_gets_them_as_it_closes()
{
    let host = Host::new(&LIST);
    let chosen = Rc::new(Cell::new(None));
    let choice = Rc::clone(&chosen);
    let mut text = String::new();
    let open = host.open(editor(vec2(200.0, 100.0), (), move |ui, (), frame| {
        ui.text_edit_singleline(&mut text);
        let button = ui.add_sized(vec2(100.0, 24.0), egui::Button::new("Menu"));
        if button.clicked() {
            let choice = Rc::clone(&choice);
            let items = vec![Item::choice("a", false, 'a')];
            frame.menu(button.rect, items, move |chosen, (), _| {
                choice.set(Some(chosen));
            });
        }
    }));
    host.take_keys();
    host.point((60, 12));
    host.click();
    host.until(&*open, || !host.has_keys());
    host.was_given_keys();

    host.point((50, 36));
    host.click();
    host.until(&*open, || host.popups().len() == 1);
    assert!(!host.was_given_keys());
    host.strike(DOWN);
    host.strike(ENTER);
    host.until(&*open, || chosen.get() == Some('a') && host.has_keys());
}

#[test]
fn a_menu_left_with_escape_or_a_click_elsewhere_chooses_nothing() {
    let host = Host::new(&LIST);
    let (open, chosen) = with_menu(&host);
    host.strike(ESCAPE);
    host.until(&*open, || host.popups().is_empty());
    drop(open);

    let (open, chosen_after) = with_menu(&host);
    host.point((700, 500));
    host.hold();
    host.until(&*open, || host.popups().is_empty());
    host.let_go();
    assert_eq!((chosen.get(), chosen_after.get()), (None, None));
}

#[test]
fn a_message_waits_until_it_is_closed_and_the_editor_draws_meanwhile() {
    let host = Host::new(&LIST);
    let (asked, closed) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let (ask, close) = (Rc::clone(&asked), Rc::clone(&closed));
    let user = host.user_who_closes("It did not save");
    let open = host.open(editor(vec2(200.0, 100.0), (), move |_, (), frame| {
        if !ask.replace(true) {
            let close = Rc::clone(&close);
            frame.after(
                |_| plugframe_ui::dialogs::alert("It did not save", "The disk is full"),
                move |(), ()| close.set(true),
            );
        }
    }));
    host.until(&*open, || closed.get());
    user.join().expect("the user closed the message");
}
