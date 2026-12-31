//! The editor in a host's X11 window, worked as a user does. The tests need an X11 display, as `xvfb-run` gives, whose
//! pointer and keys they work, and no session bus (`DBUS_SESSION_BUS_ADDRESS=disabled:`), over which the desktop's input
//! method would take the keys.

#![cfg(target_os = "linux")]

mod host;
mod input_method;

use std::cell::{Cell, RefCell};
use std::env;
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::process::{self, Command};
use std::rc::Rc;
use std::sync::mpsc;

use plugframe::testing::HostEdit;
use plugframe::{Param, Parameter, Range};
use plugframe_ui::egui::{self, KeyboardShortcut, Modifiers, vec2};
use plugframe_ui::{Item, editor, widgets};

use host::{DEADLINE, Host};
use input_method::{InputMethod, SYLLABLE};

const GAIN: Param<f64> = Param::new(&LIST, 0);
/// The X11 keycodes of the keys a test strikes.
const A: u8 = 38;
const C: u8 = 54;
const V: u8 = 55;
const CONTROL: u8 = 37;
const SHIFT: u8 = 50;
const CAPS_LOCK: u8 = 66;
const ESCAPE: u8 = 9;
const DOWN: u8 = 116;
const ENTER: u8 = 36;
const TAB: u8 = 23;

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

/// The process may end right after, and its libraries with it, which the window's thread is not to be in then: nor that
/// of an editor that failed as it opened.
#[test]
fn a_closed_editor_leaves_no_window_and_no_thread_behind() {
    let host = Host::new(&LIST);
    // A thread has the name of the one that started it, unless it is given its own: the test's, for those of the editor.
    let named = |task: &Path| fs::read_to_string(task.join("comm")).ok();
    let own = named(Path::new("/proc/thread-self"));
    // The system lists a thread for a moment after it was waited for, and says that it is on its way out: it runs no code
    // of the process's any more.
    let runs = |task: &Path| {
        let stat = fs::read_to_string(task.join("stat")).unwrap_or_default();
        // Its flags are the seventh value after its name, which is in brackets.
        stat.rsplit_once(')')
            .and_then(|(_, values)| values.split_whitespace().nth(6)?.parse::<u32>().ok())
            .is_some_and(|flags| flags & libc::PF_EXITING.unsigned_abs() == 0)
    };
    let threads = || {
        fs::read_dir("/proc/self/task")
            .expect("the system lists the threads")
            .filter_map(|task| Some(task.ok()?.path()))
            .filter(|task| named(task) == own && runs(task))
            .count()
    };
    // What the first editor starts may stay.
    drop(host.open(editor(vec2(200.0, 100.0), (), |_, (), _| {})));
    let before = threads();
    for _ in 0..10 {
        let open = host.open(editor(vec2(200.0, 100.0), (), |_, (), _| {}));
        assert_eq!(host.editor_size(), (200, 100));
        drop(open);
        assert_eq!((host.windows(), threads()), (0, before));

        let fails = editor(vec2(200.0, 100.0), (), |_, (), _| {})
            .with_style(|_| panic!("an editor that does not open"));
        assert!(panic::catch_unwind(AssertUnwindSafe(|| host.open(fails))).is_err());
        assert_eq!((host.windows(), threads()), (0, before));
    }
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
    let _open = host.open(editor(vec2(200.0, 100.0), (), |_, (), _| {}));
    assert_eq!(host.editor_size(), (200, 100));
    // The host's own windows may be Wayland's.
    assert_eq!(env::var_os(VARIABLE).as_deref(), Some(PLATFORM.as_ref()));
}

/// As on some servers of remote desktops. The test runs itself again on a display of its own.
#[test]
fn an_editor_opens_on_a_display_that_tells_of_no_monitors() {
    const NAME: &str = "an_editor_opens_on_a_display_that_tells_of_no_monitors";
    const VARIABLE: &str = "PLUGFRAME_TEST_NO_RANDR";
    if env::var_os(VARIABLE).is_none() {
        let status = Command::new("xvfb-run")
            .args([
                "--auto-servernum",
                "--server-args",
                "-screen 0 1280x1024x24 -extension RANDR",
            ])
            .arg(env::current_exe().expect("the test knows its program"))
            .args(["--exact", NAME, "--nocapture"])
            .env(VARIABLE, "1")
            .status()
            .expect("xvfb-run runs");
        assert!(status.success(), "{status}");
        return;
    }
    let host = Host::new(&LIST);
    let (editor, text) = field();
    let open = host.open(editor);
    click_field(&host, &*open);
    host.strike(A);
    host.until(&*open, || !text.borrow().is_empty());
    assert_eq!(*text.borrow(), "a");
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

/// Clicks the one field of `field`'s editor, which takes the keys.
fn click_field(host: &Host, open: &dyn plugframe::OpenEditor) {
    host.take_keys();
    host.point((60, 12));
    host.click();
    host.until(open, || !host.has_keys());
}

#[test]
fn a_key_types_by_the_keyboard_as_it_is_whatever_changed_it_out_of_the_editor() {
    let host = Host::new(&LIST);
    let (editor, text) = field();
    let open = host.open(editor);
    host.take_keys();
    host.point((700, 500));

    host.strike(CAPS_LOCK);
    click_field(&host, &*open);
    host.strike(A);
    host.until(&*open, || !text.borrow().is_empty());
    host.strike(CAPS_LOCK);
    assert_eq!(*text.borrow(), "A");

    // Shift is let go once the host's window has the keys again.
    host.hold_key(SHIFT);
    host.strike(A);
    host.until(&*open, || text.borrow().len() == 2);
    host.take_keys();
    host.point((700, 500));
    host.let_key_go(SHIFT);
    click_field(&host, &*open);
    host.strike(A);
    // The second click where the first was may select what is typed over then.
    host.until(&*open, || text.borrow().ends_with('a'));
}

#[test]
fn a_key_types_and_is_a_shortcut_by_the_layout_chosen_after_the_editor_opened() {
    const EF: [u32; 2] = [0x6c6, 0x6e6];
    const DEAD_ACUTE_AND_DIAERESIS: [u32; 2] = [0xfe51, 0xfe57];
    let host = Host::new(&LIST);
    let (editor, text) = field();
    let open = host.open(editor);
    click_field(&host, &*open);
    {
        // The Russian ф and Ф, by the keysyms such layouts name them by.
        let _russian = host.lay_out(A, EF);
        host.strike(A);
        host.strike_with(SHIFT, A);
        host.until(&*open, || text.borrow().chars().count() == 2);
        assert_eq!(*text.borrow(), "фФ");
    }
    {
        // As on AZERTY, A is where a US keyboard has another letter: Ctrl with it selects all, which is typed over.
        let _french = host.lay_out(V, [u32::from('a'), u32::from('A')]);
        host.strike_with(CONTROL, V);
        host.strike(C);
        host.until(&*open, || *text.borrow() == "c");
    }
    // Accents that wait for their letter wait for none with Ctrl: the key is the one a US keyboard has there.
    let _accents = host.lay_out(A, DEAD_ACUTE_AND_DIAERESIS);
    host.strike_with(CONTROL, A);
    host.strike(V);
    host.until(&*open, || text.borrow().ends_with('v'));
    assert_eq!(*text.borrow(), "v");
}

#[test]
fn a_key_held_is_pressed_once_and_repeated_until_it_is_let_go() {
    let host = Host::new(&LIST);
    let text = Rc::new(RefCell::new(String::new()));
    let taken = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (Rc::clone(&text), Rc::clone(&taken));
    let open = host.open(editor(vec2(200.0, 100.0), (), move |ui, (), frame| {
        ui.text_edit_singleline(&mut *shown.borrow_mut());
        seen.borrow_mut()
            .extend(frame.raw_keys().iter().map(|key| (key.pressed, key.repeat)));
    }));
    click_field(&host, &*open);
    host.hold_key(A);
    host.until(&*open, || text.borrow().len() > 3);
    host.let_key_go(A);
    host.until(&*open, || taken.borrow().last() == Some(&(false, false)));
    let taken = taken.borrow();
    assert_eq!(taken.first(), Some(&(true, false)));
    let repeated = &taken[1..taken.len() - 1];
    assert!(repeated.iter().all(|key| *key == (true, true)), "{taken:?}");
}

#[test]
fn a_text_the_host_copied_is_pasted_though_the_host_gives_it_on_its_main_thread_alone() {
    let host = Host::new(&LIST);
    let (editor, text) = field();
    let open = host.open(editor);
    click_field(&host, &*open);
    host.copy();
    host.strike_with(CONTROL, V);
    host.until(&*open, || {
        host.give_copied("from the host");
        *text.borrow() == "from the host"
    });
}

#[test]
fn the_keys_struck_after_a_paste_come_after_its_text_however_late_the_clipboard_gives_it() {
    let host = Host::new(&LIST);
    let texts = Rc::new(RefCell::new([String::new(), String::new()]));
    let shown = Rc::clone(&texts);
    let open = host.open(editor(vec2(200.0, 100.0), (), move |ui, (), _| {
        for text in &mut *shown.borrow_mut() {
            ui.text_edit_singleline(text);
        }
    }));
    click_field(&host, &*open);
    host.copy();
    host.strike_with(CONTROL, V);
    host.strike(A);
    // It leaves the field the text is for.
    host.strike(TAB);
    host.strike(C);
    host.catch_up(&*open);
    host.until(&*open, || {
        host.give_copied("from the host");
        !texts.borrow()[1].is_empty()
    });
    assert_eq!(*texts.borrow(), ["from the hosta", "c"]);
}

#[test]
fn the_size_that_fits_follows_the_host_s_window() {
    let host = Host::new(&LIST);
    let fits = Rc::new(Cell::new(None));
    let fit = Rc::clone(&fits);
    let open = host.open(editor(vec2(200.0, 100.0), (), move |_, (), frame| {
        fit.set(frame.fit_size());
    }));
    host.until(&*open, || fits.get().is_some());
    let before = fits.get();
    host.move_to((0, 200));
    host.until(&*open, || fits.get() != before);
    host.move_to((0, 0));
    host.until(&*open, || fits.get() == before);
}

/// The input method may start after the editor, start anew, or stop answering for a while. The test runs itself again on
/// a bus of its own, away from the desktop's input method.
#[test]
fn an_input_method_is_typed_with_whenever_it_is_there() {
    const NAME: &str = "an_input_method_is_typed_with_whenever_it_is_there";
    const VARIABLE: &str = "PLUGFRAME_TEST_BUS";
    if env::var_os(VARIABLE).is_none() {
        // Keeps the display's pointer and keys from the other tests meanwhile.
        let _host = Host::new(&LIST);
        // The usual bus starts the services installed, the desktop's own input method among them.
        let config = env::temp_dir().join(format!("plugframe-test-bus-{}.conf", process::id()));
        fs::write(
            &config,
            r#"<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><policy context="default">
            <allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/>
            </policy></busconfig>"#,
        )
        .expect("the test's temporary folder can be written");
        let status = Command::new("dbus-run-session")
            .arg("--config-file")
            .arg(&config)
            .arg("--")
            .arg(env::current_exe().expect("the test knows its program"))
            .args(["--exact", NAME, "--nocapture"])
            .env(VARIABLE, "1")
            .status()
            .expect("dbus-run-session runs");
        let _ = fs::remove_file(config);
        assert!(status.success(), "{status}");
        return;
    }
    let host = Host::new(&LIST);
    let (editor, text) = field();
    let open = host.open(editor);
    let typed = |expected: &str| {
        host.strike(A);
        host.until(&*open, || !text.borrow().is_empty());
        assert_eq!(text.take(), expected);
    };
    click_field(&host, &*open);
    typed("a");

    let input_method = InputMethod::start();
    host.until(&*open, || input_method.has_focus());
    typed(SYLLABLE);
    // Its answer is there in time, though the host comes to it late.
    input_method.think(true);
    host.strike(A);
    host.until(&*open, || input_method.asked() > 1);
    // Behind the timer, at which the key waits for longer than it is to by then.
    host.keep_waiting();
    input_method.think(false);
    #[expect(
        clippy::disallowed_methods,
        reason = "a host held up for longer than the editor waits for an answer"
    )]
    std::thread::sleep(std::time::Duration::from_millis(1200));
    host.until(&*open, || !text.borrow().is_empty());
    assert_eq!(text.take(), SYLLABLE);

    drop(input_method);
    let input_method = InputMethod::start();
    host.until(&*open, || input_method.has_focus());
    typed(SYLLABLE);

    // It goes behind clicks out of the field and back in, which the host comes to late. The last one has a frame drawn
    // between the way back and what follows it.
    host.point((100, 80));
    host.click();
    host.point((60, 12));
    host.click();
    host.click();
    host.keep_waiting();
    drop(input_method);
    host.catch_up(&*open);
    let input_method = InputMethod::start();
    host.until(&*open, || input_method.has_focus());
    typed(SYLLABLE);

    input_method.hang(true);
    typed("a");
    input_method.hang(false);
    host.take_keys();
    host.until(&*open, || host.has_keys());
    click_field(&host, &*open);
    host.until(&*open, || input_method.has_focus());
    typed(SYLLABLE);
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
    let user = host.user_who_closes("It did not save", |_| {});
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

#[test]
fn a_message_ends_the_drag_of_a_button_let_go_and_takes_the_keys_struck_meanwhile() {
    let host = Host::new(&LIST);
    // Away from the message, which opens in the corner or the middle of the display.
    host.move_to((0, 600));
    let text = Rc::new(RefCell::new(String::new()));
    let closed = Rc::new(Cell::new(false));
    let (let_go, seen) = mpsc::channel();
    let (shown, close) = (Rc::clone(&text), Rc::clone(&closed));
    let mut asked = false;
    let open = host.open(editor(vec2(200.0, 100.0), (), move |ui, (), frame| {
        ui.text_edit_singleline(&mut *shown.borrow_mut());
        let save = ui.add_sized(vec2(100.0, 24.0), egui::Button::new("Save"));
        if save.is_pointer_button_down_on() && !asked {
            asked = true;
            let close = Rc::clone(&close);
            frame.after(
                |_| plugframe_ui::dialogs::alert("It did not save", "The disk is full"),
                move |(), ()| close.set(true),
            );
        } else if asked && !ui.input(|input| input.pointer.any_down()) {
            // The user waits for the first alone.
            let _ = let_go.send(());
        }
    }));
    let behind = host.editor_window();
    let user = host.user_who_closes("It did not save", move |user| {
        user.strike_in(behind, SHIFT, A);
        // After the keys, which the editor took by the time it saw this.
        user.let_go();
        seen.recv_timeout(DEADLINE).is_ok()
    });
    host.point((50, 636));
    host.hold();
    host.until(&*open, || closed.get());
    let ended = user.join().expect("the user closed the message");
    assert!(ended, "the button was let go while the message was open");

    host.move_to((0, 0));
    click_field(&host, &*open);
    host.strike(A);
    host.until(&*open, || !text.borrow().is_empty());
    assert_eq!(*text.borrow(), "a");
}
