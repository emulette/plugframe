//! A host's window with an editor in it, whose main thread is the test's.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use plugframe::testing::HostEdit;
use plugframe::{
    Editor, EditorContext, HostEdits, OpenEditor, Parameter, Parameters, ParentWindow,
};
use plugframe_ui::EguiEditor;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ButtonPressEvent,
    ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask,
    GetGeometryReply, InputFocus, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, KeyButMask,
    MOTION_NOTIFY_EVENT, MapState, Motion, MotionNotifyEvent, PropMode, SELECTION_NOTIFY_EVENT,
    SelectionNotifyEvent, Window, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// Long past what the editor takes, for a machine under load.
pub const DEADLINE: Duration = Duration::from_secs(5);

/// How long the editor may go without asking for the main thread before the test looks again.
const LOOK: Duration = Duration::from_millis(100);

/// Kept open while the tests run: a display such as Xvfb starts anew as its last client goes, and refuses who comes
/// meanwhile.
static OPEN: OnceLock<RustConnection> = OnceLock::new();

/// The display's one pointer and its keys, which one test has at a time.
static HANDS: Mutex<()> = Mutex::new(());

/// What the editor asks the host, which it does on the main thread alone.
struct Edits {
    thread: ThreadId,
    made: RefCell<Vec<HostEdit>>,
    agrees: Cell<bool>,
    asked: Arc<(Mutex<bool>, Condvar)>,
}

impl Edits {
    fn note(&self, edit: HostEdit) {
        assert_eq!(thread::current().id(), self.thread);
        self.made.borrow_mut().push(edit);
    }
}

impl HostEdits for Edits {
    fn begin(&self, index: usize) {
        self.note(HostEdit::Begin(index));
    }

    fn perform(&self, index: usize, normalized: f64) {
        self.note(HostEdit::Perform(index, normalized));
    }

    fn end(&self, index: usize) {
        self.note(HostEdit::End(index));
    }

    fn resize(&self, width: f64, height: f64) -> bool {
        self.note(HostEdit::Resize(width, height));
        self.agrees.get()
    }

    fn event_wake(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
        let asked = Arc::clone(&self.asked);
        Some(Box::new(move || {
            *asked.0.lock().expect("no thread panicked") = true;
            asked.1.notify_all();
        }))
    }
}

/// Has the display take input as from its own pointer and keys.
fn fake(connection: &RustConnection, root: Window, kind: u8, detail: u8, at: (i16, i16)) {
    connection
        .xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, root, at.0, at.1, 0)
        .expect("the display answers")
        .check()
        .expect("the display lets a test work it");
}

/// The user on a thread of their own, in `Host::user_who_closes`.
pub struct User<'a> {
    connection: &'a RustConnection,
    root: Window,
}

impl User<'_> {
    /// Strikes `key` with `held` held, `window` having the keys.
    pub fn strike_in(&self, window: Window, held: u8, key: u8) {
        self.connection
            .set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME)
            .expect("the display answers")
            .check()
            .expect("the window is shown");
        for (kind, key) in [
            (KEY_PRESS_EVENT, held),
            (KEY_PRESS_EVENT, key),
            (KEY_RELEASE_EVENT, key),
            (KEY_RELEASE_EVENT, held),
        ] {
            fake(self.connection, self.root, kind, key, (0, 0));
        }
    }

    /// Lets the pointer's button go.
    pub fn let_go(&self) {
        fake(self.connection, self.root, BUTTON_RELEASE_EVENT, 1, (0, 0));
    }
}

pub struct Host {
    connection: RustConnection,
    root: Window,
    window: Window,
    parameters: Arc<Parameters>,
    edits: Rc<Edits>,
    _hands: MutexGuard<'static, ()>,
}

impl Host {
    pub fn new(parameters: &'static [Parameter]) -> Self {
        // A test that failed leaves the display as it is for the next.
        let hands = HANDS.lock().unwrap_or_else(PoisonError::into_inner);
        let connect = || RustConnection::connect(None).expect("the tests run on an X11 display");
        OPEN.get_or_init(|| connect().0);
        let (connection, screen) = connect();
        let root = connection.setup().roots[screen].root;
        let window = connection.generate_id().expect("the display answers");
        connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                800,
                600,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new().event_mask(EventMask::KEY_PRESS | EventMask::FOCUS_CHANGE),
            )
            .and_then(|_| connection.map_window(window))
            .expect("the display answers")
            .check()
            .expect("the display shows a window");
        Self {
            connection,
            root,
            window,
            parameters: Arc::new(Parameters::new(parameters)),
            edits: Rc::new(Edits {
                thread: thread::current().id(),
                made: RefCell::default(),
                agrees: Cell::new(true),
                asked: Arc::default(),
            }),
            _hands: hands,
        }
    }

    pub fn agrees_to_resize(&self, agrees: bool) {
        self.edits.agrees.set(agrees);
    }

    pub fn open<S: 'static>(&self, editor: EguiEditor<S>) -> Box<dyn OpenEditor> {
        self.open_at(None, editor)
    }

    pub fn open_at<S: 'static>(
        &self,
        scale: Option<f64>,
        mut editor: EguiEditor<S>,
    ) -> Box<dyn OpenEditor> {
        let handle = ptr::without_provenance_mut::<c_void>(
            usize::try_from(self.window).expect("a window's ID fits a pointer"),
        );
        let handle = NonNull::new(handle).expect("a window's ID is not 0");
        // SAFETY: the host's window outlives the editor, which each test drops first, on this thread.
        let parent = unsafe { ParentWindow::new(handle) };
        let context = EditorContext::new(
            Arc::clone(&self.parameters),
            Rc::clone(&self.edits) as Rc<dyn HostEdits>,
        );
        editor
            .open(parent, scale, context)
            .expect("the editor opens")
    }

    /// Has the editor take its events until `done`.
    pub fn until(&self, open: &dyn OpenEditor, done: impl Fn() -> bool) {
        let deadline = Instant::now() + DEADLINE;
        loop {
            open.take_events();
            if done() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the editor did not get there: {:?}",
                self.edits()
            );
            let (asked, changed) = &*self.edits.asked;
            let asked = asked.lock().expect("no thread panicked");
            let (mut asked, _) = changed
                .wait_timeout_while(asked, LOOK, |asked| !*asked)
                .expect("no thread panicked");
            *asked = false;
        }
    }

    /// Stays away from the editor, as a host held up does, until all that came to it before waits for this thread. What
    /// comes asks for the thread once until it is taken, and the editor's timer each time: of two askings, one is the
    /// timer's, behind the rest.
    pub fn keep_waiting(&self) {
        let (asked, changed) = &*self.edits.asked;
        *asked.lock().expect("no thread panicked") = false;
        for _ in 0..2 {
            let asked = asked.lock().expect("no thread panicked");
            let (mut asked, waited) = changed
                .wait_timeout_while(asked, DEADLINE, |asked| !*asked)
                .expect("no thread panicked");
            assert!(!waited.timed_out(), "the editor's timer stands still");
            *asked = false;
        }
    }

    /// Has the editor take what came to it so far.
    pub fn catch_up(&self, open: &dyn OpenEditor) {
        self.keep_waiting();
        open.take_events();
    }

    pub fn edits(&self) -> Vec<HostEdit> {
        self.edits.made.borrow().clone()
    }

    pub fn value(&self, index: usize) -> f64 {
        self.parameters.normalized(index)
    }

    /// How many windows are in the host's.
    pub fn windows(&self) -> usize {
        let tree = self
            .connection
            .query_tree(self.window)
            .expect("the display answers")
            .reply()
            .expect("the host's window is there");
        tree.children.len()
    }

    /// The editor's window in the host's.
    pub fn editor_window(&self) -> Window {
        let tree = self
            .connection
            .query_tree(self.window)
            .expect("the display answers")
            .reply()
            .expect("the host's window is there");
        *tree.children.last().expect("the editor opened a window")
    }

    pub fn editor_size(&self) -> (u16, u16) {
        let geometry = self
            .connection
            .get_geometry(self.editor_window())
            .expect("the display answers")
            .reply()
            .expect("the editor's window is there");
        (geometry.width, geometry.height)
    }

    pub fn press(&self, at: (i16, i16)) {
        self.press_in(self.editor_window(), at);
    }

    pub fn press_in(&self, window: Window, at: (i16, i16)) {
        self.move_in(window, at, KeyButMask::default());
        self.button(window, BUTTON_PRESS_EVENT, at, KeyButMask::default());
    }

    pub fn drag_to(&self, at: (i16, i16)) {
        self.move_in(self.editor_window(), at, KeyButMask::BUTTON1);
    }

    pub fn release(&self, at: (i16, i16)) {
        self.release_in(self.editor_window(), at);
    }

    pub fn release_in(&self, window: Window, at: (i16, i16)) {
        self.button(window, BUTTON_RELEASE_EVENT, at, KeyButMask::BUTTON1);
    }

    /// Gives the host's window the keys, as the user working in it has.
    pub fn take_keys(&self) {
        self.connection
            .set_input_focus(InputFocus::PARENT, self.window, x11rb::CURRENT_TIME)
            .expect("the display answers")
            .check()
            .expect("the host's window is shown");
    }

    /// Whether the host's window has the keys.
    pub fn has_keys(&self) -> bool {
        self.focus() == self.window
    }

    fn focus(&self) -> Window {
        self.connection
            .get_input_focus()
            .expect("the display answers")
            .reply()
            .expect("the display says")
            .focus
    }

    /// Moves the display's pointer over the editor.
    pub fn point(&self, at: (i16, i16)) {
        self.fake(MOTION_NOTIFY_EVENT, 0, at);
    }

    /// Presses the key with the X11 keycode `key`, and lets it go, as the user does.
    pub fn strike(&self, key: u8) {
        self.fake(KEY_PRESS_EVENT, key, (0, 0));
        self.fake(KEY_RELEASE_EVENT, key, (0, 0));
    }

    /// Presses `key`, which stays held until `let_key_go`.
    pub fn hold_key(&self, key: u8) {
        self.fake(KEY_PRESS_EVENT, key, (0, 0));
    }

    pub fn let_key_go(&self, key: u8) {
        self.fake(KEY_RELEASE_EVENT, key, (0, 0));
    }

    /// Strikes `key` while `held` is held.
    pub fn strike_with(&self, held: u8, key: u8) {
        self.fake(KEY_PRESS_EVENT, held, (0, 0));
        self.strike(key);
        self.fake(KEY_RELEASE_EVENT, held, (0, 0));
    }

    /// Another thread, as a user who does `first` once the window titled `title` shows, and closes it with the Enter key,
    /// while the editor holds this one. It ends with what `first` gave.
    pub fn user_who_closes<T: Send + 'static>(
        &self,
        title: &'static str,
        first: impl FnOnce(&User) -> T + Send + 'static,
    ) -> thread::JoinHandle<T> {
        const ENTER: u8 = 36;
        let root = self.root;
        thread::spawn(move || {
            let (connection, _) = RustConnection::connect(None).expect("the display answers");
            connection
                .change_window_attributes(
                    root,
                    &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
                )
                .expect("the display answers")
                .check()
                .expect("the display tells of its windows");
            let is_shown = || {
                let tree = connection
                    .query_tree(root)
                    .expect("the display answers")
                    .reply()
                    .expect("the root is there");
                tree.children.into_iter().any(|window| {
                    connection
                        .get_property(false, window, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 64)
                        .ok()
                        .and_then(|cookie| cookie.reply().ok())
                        .is_some_and(|name| name.value == title.as_bytes())
                        && connection
                            .set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME)
                            .is_ok_and(|cookie| cookie.check().is_ok())
                })
            };
            while !is_shown() {
                connection.wait_for_event().expect("the display answers");
            }
            let given = first(&User {
                connection: &connection,
                root,
            });
            assert!(is_shown(), "the window stays until the user closes it");
            for kind in [KEY_PRESS_EVENT, KEY_RELEASE_EVENT] {
                fake(&connection, root, kind, ENTER, (0, 0));
            }
            given
        })
    }

    /// Clicks where the pointer is, as the user does.
    pub fn click(&self) {
        self.hold();
        self.let_go();
    }

    pub fn hold(&self) {
        self.fake(BUTTON_PRESS_EVENT, 1, (0, 0));
    }

    pub fn let_go(&self) {
        self.fake(BUTTON_RELEASE_EVENT, 1, (0, 0));
    }

    /// Whether the clipboard holds something.
    pub fn has_copied(&self) -> bool {
        let clipboard = self
            .connection
            .intern_atom(false, b"CLIPBOARD")
            .expect("the display answers")
            .reply()
            .expect("the display names the clipboard");
        self.connection
            .get_selection_owner(clipboard.atom)
            .expect("the display answers")
            .reply()
            .expect("the display says")
            .owner
            != x11rb::NONE
    }

    /// Takes the clipboard as a host does that gives what it copied on this thread alone, in `give_copied`.
    pub fn copy(&self) {
        self.connection
            .set_selection_owner(self.window, self.atom("CLIPBOARD"), x11rb::CURRENT_TIME)
            .expect("the display answers")
            .check()
            .expect("the host's window takes the clipboard");
    }

    /// Gives `text`, which the host copied, to those that asked for it since.
    pub fn give_copied(&self, text: &str) {
        self.focus();
        while let Some(event) = self
            .connection
            .poll_for_event()
            .expect("the display answers")
        {
            let Event::SelectionRequest(asked) = event else {
                continue;
            };
            let utf8 = self.atom("UTF8_STRING");
            let property = if asked.target == utf8 {
                self.connection
                    .change_property8(
                        PropMode::REPLACE,
                        asked.requestor,
                        asked.property,
                        utf8,
                        text.as_bytes(),
                    )
                    .expect("the display answers")
                    .check()
                    .expect("who asked is there");
                asked.property
            } else {
                x11rb::NONE
            };
            self.send(
                asked.requestor,
                SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: asked.time,
                    requestor: asked.requestor,
                    selection: asked.selection,
                    target: asked.target,
                    property,
                },
            );
        }
    }

    fn atom(&self, name: &str) -> u32 {
        self.connection
            .intern_atom(false, name.as_bytes())
            .expect("the display answers")
            .reply()
            .expect("the display names an atom")
            .atom
    }

    /// Moves the host's window, as the user drags it.
    pub fn move_to(&self, at: (i32, i32)) {
        self.connection
            .configure_window(self.window, &ConfigureWindowAux::new().x(at.0).y(at.1))
            .expect("the display answers")
            .check()
            .expect("the host's window is there");
    }

    /// Has the key with the X11 keycode `key` type `keysyms`, without and with Shift, as another layout of the
    /// keyboard has it, until what is given back drops.
    pub fn lay_out(&self, key: u8, keysyms: [u32; 2]) -> impl Drop {
        struct Before(RustConnection, u8, u8, Vec<u32>);
        impl Drop for Before {
            fn drop(&mut self) {
                let Self(connection, key, per_key, keysyms) = self;
                let _ = connection
                    .change_keyboard_mapping(1, *key, *per_key, keysyms)
                    .map(|cookie| cookie.check());
            }
        }
        let (connection, _) = RustConnection::connect(None).expect("the display answers");
        let before = connection
            .get_keyboard_mapping(key, 1)
            .expect("the display answers")
            .reply()
            .expect("the key is on the keyboard");
        connection
            .change_keyboard_mapping(1, key, 2, &keysyms)
            .expect("the display answers")
            .check()
            .expect("the display takes a layout");
        Before(connection, key, before.keysyms_per_keycode, before.keysyms)
    }

    fn fake(&self, kind: u8, detail: u8, at: (i16, i16)) {
        fake(&self.connection, self.root, kind, detail, at);
    }

    /// The keys that reached the host's window since this was last asked, as their X11 keycodes, those pressed alone.
    pub fn keys(&self) -> Vec<u8> {
        self.focus();
        let mut keys = Vec::new();
        while let Some(event) = self
            .connection
            .poll_for_event()
            .expect("the display answers")
        {
            if let Event::KeyPress(key) = event {
                keys.push(key.detail);
            }
        }
        keys
    }

    /// Whether the host's window was given the keys since this or `keys` was last asked.
    pub fn was_given_keys(&self) -> bool {
        self.focus();
        let mut given = false;
        while let Some(event) = self
            .connection
            .poll_for_event()
            .expect("the display answers")
        {
            given |= matches!(event, Event::FocusIn(_));
        }
        given
    }

    /// The popups on the display, in front of the host's window, the last opened last, with where they are.
    pub fn popups(&self) -> Vec<(Window, GetGeometryReply)> {
        let tree = self
            .connection
            .query_tree(self.root)
            .expect("the display answers")
            .reply()
            .expect("the root is there");
        tree.children
            .into_iter()
            .filter(|&window| {
                self.connection
                    .get_window_attributes(window)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok())
                    .is_some_and(|it| it.override_redirect && it.map_state == MapState::VIEWABLE)
            })
            .filter_map(|window| {
                let geometry = self.connection.get_geometry(window).ok()?.reply().ok()?;
                Some((window, geometry))
            })
            .collect()
    }

    fn button(&self, window: Window, kind: u8, at: (i16, i16), state: KeyButMask) {
        let event = ButtonPressEvent {
            response_type: kind,
            detail: 1,
            sequence: 0,
            time: x11rb::CURRENT_TIME,
            root: self.root,
            event: window,
            child: x11rb::NONE,
            root_x: at.0,
            root_y: at.1,
            event_x: at.0,
            event_y: at.1,
            state,
            same_screen: true,
        };
        self.send(window, event);
    }

    fn move_in(&self, window: Window, at: (i16, i16), state: KeyButMask) {
        let event = MotionNotifyEvent {
            response_type: MOTION_NOTIFY_EVENT,
            detail: Motion::NORMAL,
            sequence: 0,
            time: x11rb::CURRENT_TIME,
            root: self.root,
            event: window,
            child: x11rb::NONE,
            root_x: at.0,
            root_y: at.1,
            event_x: at.0,
            event_y: at.1,
            state,
            same_screen: true,
        };
        self.send(window, event);
    }

    fn send(&self, window: Window, event: impl Into<[u8; 32]>) {
        self.connection
            .send_event(false, window, EventMask::NO_EVENT, event)
            .expect("the display answers")
            .check()
            .expect("the window is there");
    }
}
