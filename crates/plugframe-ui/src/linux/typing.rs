//! The text an input method composes in a field of the editor, as the desktop's input methods give it over IBus's
//! portal on D-Bus, which Fcitx answers too.
//!
//! While a field is typed in, each key goes to the input method first, and to the editor once it answered that it did
//! not take it, those after it waiting: the main thread waits for none. What the input method composes shows in the
//! field, as egui draws it, and its candidates by the field's cursor. A key it took comes to the editor as a key an
//! input method takes, which types nothing. Without an input method, or with one that stops answering, the keys type
//! what the keyboard's layout says.
//!
//! A thread of its own connects, and hands on what the input method says until the window closes.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::mem;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use egui::output::IMEOutput;
use egui::{IMEPurpose, RawInput};
use keyboard_types::{Key, KeyState, KeyboardEvent, NamedKey};
use x11rb::protocol::xproto::KeyPressEvent;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::{Message, Type};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::errors::NoInputMethod;
use super::keys;
use super::painter::{Link, Sent};
use super::window::WindowContext;
use super::x11;
use crate::composition::{Composition, interrupts};

const PORTAL: &str = "org.freedesktop.portal.IBus";
const CONTEXT: &str = "org.freedesktop.IBus.InputContext";

/// The input context shows what is composed itself, and is told as it gets the keys and loses them.
const CAPABILITIES: u32 = 1 | 1 << 3;

/// Marks a key let go, among the modifiers the input method is told.
const RELEASED: u32 = 1 << 30;

/// How far an X11 keycode is over the kernel's, which the input methods count by.
const OVER_KERNEL: u8 = 8;

/// How long a key waits for the input method, before the editor goes on without one.
const PATIENCE: Duration = Duration::from_secs(1);

/// What the input method said, for the main thread.
pub(super) enum Said {
    /// It takes keys from now on.
    Ready,
    /// The answer to a call: for a key, whether it took it.
    Answered {
        call: NonZeroU32,
        took: bool,
    },
    Committed(String),
    /// Composes this; empty once it composes nothing.
    Composes(String),
    /// Gives the key with this kernel keycode, which it took, back.
    GaveBack {
        keycode: u32,
        released: bool,
    },
    /// It is gone.
    Gone,
}

/// What the input method is told or asked.
enum Call {
    Capabilities,
    FocusIn,
    FocusOut,
    Reset,
    /// The key's keysym, its kernel keycode and the modifiers held.
    Key(u32, u32, u32),
    /// Left, top, width and height, on the screen in pixels.
    Cursor([i32; 4]),
    Destroy,
}

/// The input method's side of the window.
struct Context {
    connection: Connection,
    path: OwnedObjectPath,
}

impl Context {
    /// Makes `call`, whose answer comes as `Said::Answered` of the call given back; none for one not sent.
    fn call(&self, call: &Call) -> Option<NonZeroU32> {
        let (interface, member) = match call {
            Call::Capabilities => (CONTEXT, "SetCapabilities"),
            Call::FocusIn => (CONTEXT, "FocusIn"),
            Call::FocusOut => (CONTEXT, "FocusOut"),
            Call::Reset => (CONTEXT, "Reset"),
            Call::Key(..) => (CONTEXT, "ProcessKeyEvent"),
            Call::Cursor(_) => (CONTEXT, "SetCursorLocation"),
            Call::Destroy => ("org.freedesktop.IBus.Service", "Destroy"),
        };
        let message = Message::method_call(&self.path, member)
            .and_then(|message| message.destination(PORTAL))
            .and_then(|message| message.interface(interface))
            .and_then(|message| match *call {
                Call::Capabilities => message.build(&(CAPABILITIES,)),
                Call::Key(keysym, keycode, state) => message.build(&(keysym, keycode, state)),
                Call::Cursor([x, y, width, height]) => message.build(&(x, y, width, height)),
                Call::FocusIn | Call::FocusOut | Call::Reset | Call::Destroy => message.build(&()),
            })
            .and_then(|message| self.connection.send(&message).map(|()| message));
        match message {
            Ok(message) => Some(message.primary_header().serial_num()),
            Err(error) => {
                log::warn!("the editor did not reach the input method: {error}");
                None
            }
        }
    }
}

/// Where the thread that connects is, which the window and it share.
#[derive(Default)]
enum Reached {
    #[default]
    Connecting,
    Open(Context),
    /// The window closed, or goes on without an input method.
    Over,
}

#[derive(Clone, Default)]
struct Line(Arc<Mutex<Reached>>);

impl Line {
    fn reached(&self) -> MutexGuard<'_, Reached> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn call(&self, call: &Call) -> Option<NonZeroU32> {
        match &*self.reached() {
            Reached::Open(context) => context.call(call),
            Reached::Connecting | Reached::Over => None,
        }
    }

    /// Lets the input method go, which ends the thread.
    fn hang_up(&self) {
        let reached = mem::replace(&mut *self.reached(), Reached::Over);
        if let Reached::Open(context) = reached {
            context.call(&Call::Destroy);
            if let Err(error) = context.connection.close() {
                log::debug!("the input method's connection did not close: {error}");
            }
        }
    }
}

/// Connects to the input method, and hands what it says to `link` until `line` is over.
fn listen(line: &Line, link: &Link) -> zbus::Result<()> {
    let connection = Connection::session()?;
    let messages = MessageIterator::from(&connection);
    let reply = connection.call_method(
        Some(PORTAL),
        "/org/freedesktop/IBus",
        Some("org.freedesktop.IBus.Portal"),
        "CreateInputContext",
        &("plugframe",),
    )?;
    let path: OwnedObjectPath = reply.body().deserialize()?;
    for rule in [
        format!("type='signal',sender='{PORTAL}',interface='{CONTEXT}',path='{path}'"),
        format!("type='signal',member='NameOwnerChanged',arg0='{PORTAL}'"),
    ] {
        connection.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "AddMatch",
            &(rule,),
        )?;
    }
    let context = Context { connection, path };
    context.call(&Call::Capabilities);
    {
        let mut reached = line.reached();
        if matches!(*reached, Reached::Over) {
            return Ok(());
        }
        *reached = Reached::Open(context);
    }
    link.send(Sent::Said(Said::Ready));
    for message in messages {
        if let Some(said) = said(&message?) {
            link.send(Sent::Said(said));
        }
    }
    Ok(())
}

/// What `message` says; none for one that is not for the editor, or that is not as IBus has it.
fn said(message: &Message) -> Option<Said> {
    let header = message.header();
    let body = message.body();
    match message.message_type() {
        kind @ (Type::MethodReturn | Type::Error) => Some(Said::Answered {
            call: header.reply_serial()?,
            took: kind == Type::MethodReturn && body.deserialize().unwrap_or(false),
        }),
        Type::Signal => match header.member()?.as_str() {
            "CommitText" => {
                let text: OwnedValue = body.deserialize().ok()?;
                Some(Said::Committed(text_of(&text)?))
            }
            "UpdatePreeditText" => {
                let (text, _cursor, visible): (OwnedValue, u32, bool) = body.deserialize().ok()?;
                let text = if visible {
                    text_of(&text)?
                } else {
                    String::new()
                };
                Some(Said::Composes(text))
            }
            "HidePreeditText" => Some(Said::Composes(String::new())),
            "ForwardKeyEvent" => {
                let (_keysym, keycode, state): (u32, u32, u32) = body.deserialize().ok()?;
                Some(Said::GaveBack {
                    keycode,
                    released: state & RELEASED != 0,
                })
            }
            "NameOwnerChanged" => Some(Said::Gone),
            _ => None,
        },
        Type::MethodCall => None,
    }
}

/// The text of `value`, an `IBusText`: a structure of its name, what is attached to it, the text and its attributes.
fn text_of(value: &Value<'_>) -> Option<String> {
    match value {
        Value::Value(inner) => text_of(inner),
        Value::Structure(text) => match text.fields() {
            [Value::Str(name), _, Value::Str(text), ..] if name.as_str() == "IBusText" => {
                Some(text.as_str().to_owned())
            }
            _ => None,
        },
        _ => None,
    }
}

/// A key pressed or let go, as the window's thread took it, and as the display gave it where it did.
#[derive(Clone)]
pub(super) struct Pressed {
    pub(super) key: KeyboardEvent,
    pub(super) raw: Option<KeyPressEvent>,
}

impl Pressed {
    /// The key as one an input method took: it types nothing. One let go is let go all the same.
    fn taken(mut self) -> Self {
        if self.key.state == KeyState::Down {
            self.key.key = Key::Named(NamedKey::Process);
        }
        self
    }

    fn is(&self, keycode: u32, released: bool) -> bool {
        self.raw.is_some_and(|raw| kernel_keycode(&raw) == keycode)
            && (self.key.state == KeyState::Up) == released
    }
}

fn kernel_keycode(raw: &KeyPressEvent) -> u32 {
    u32::from(raw.detail.saturating_sub(OVER_KERNEL))
}

/// A key on its way.
struct Waiting {
    pressed: Pressed,
    /// The call that asked the input method about it; none for one it was not asked about.
    call: Option<NonZeroU32>,
    /// What it answered.
    took: Option<bool>,
    since: Instant,
}

/// The keys the input method has, in the order they were typed.
#[derive(Default)]
struct Queue {
    waiting: VecDeque<Waiting>,
    /// The last key it took, which it may give back after it said so.
    last_taken: Option<Pressed>,
}

impl Queue {
    fn push(&mut self, pressed: Pressed, call: Option<NonZeroU32>) {
        self.waiting.push_back(Waiting {
            pressed,
            took: call.is_none().then_some(false),
            call,
            since: Instant::now(),
        });
    }

    /// Notes the answer to `call`: the keys that are the editor's now.
    fn answered(&mut self, call: NonZeroU32, took: bool) -> Vec<Pressed> {
        if let Some(waiting) = self
            .waiting
            .iter_mut()
            .find(|waiting| waiting.call == Some(call))
        {
            waiting.took = Some(took);
        }
        let mut done = Vec::new();
        while let Some(took) = self.waiting.front().and_then(|waiting| waiting.took)
            && let Some(Waiting { pressed, .. }) = self.waiting.pop_front()
        {
            if took {
                self.last_taken = Some(pressed.clone());
                done.push(pressed.taken());
            } else {
                done.push(pressed);
            }
        }
        done
    }

    /// The key with the kernel's `keycode` the input method gives back, once.
    fn gave_back(&mut self, keycode: u32, released: bool) -> Option<Pressed> {
        if let Some(waiting) = self
            .waiting
            .iter()
            .find(|waiting| waiting.pressed.is(keycode, released))
        {
            return Some(waiting.pressed.clone());
        }
        self.last_taken
            .take_if(|pressed| pressed.is(keycode, released))
    }

    /// Every key, as the input method took none.
    fn give_up(&mut self) -> Vec<Pressed> {
        self.waiting
            .drain(..)
            .map(|waiting| waiting.pressed)
            .collect()
    }
}

/// What an editor's window does with its input method.
pub(crate) struct Composer {
    window: WindowContext,
    /// The window's input, which egui takes as it draws.
    input: Rc<RefCell<RawInput>>,
    /// The input method, from the first field typed in on.
    line: RefCell<Option<Line>>,
    composition: RefCell<Composition>,
    /// The call that has the input method drop a composition: what it says before the answer is of that one.
    dropping: Cell<Option<NonZeroU32>>,
    queue: RefCell<Queue>,
    /// The input method was told that a field is typed in.
    told: Cell<bool>,
    /// Where it was told the field's cursor is on the screen, in pixels.
    cursor: Cell<Option<[i32; 4]>>,
}

/// Has `window` give the composition of its input method to egui, as events in `input`.
pub(crate) fn take_text_input(
    window: &WindowContext,
    input: Rc<RefCell<RawInput>>,
) -> Option<Rc<Composer>> {
    let composer = Rc::new(Composer {
        window: window.clone(),
        input,
        line: RefCell::default(),
        composition: RefCell::default(),
        dropping: Cell::new(None),
        queue: RefCell::default(),
        told: Cell::new(false),
        cursor: Cell::new(None),
    });
    window.compose_with(&composer);
    Some(composer)
}

impl Composer {
    fn call(&self, call: &Call) -> Option<NonZeroU32> {
        self.line.borrow().as_ref()?.call(call)
    }

    fn connect(&self) {
        let mut line = self.line.borrow_mut();
        if line.is_some() {
            return;
        }
        let new = line.insert(Line::default()).clone();
        let link = Arc::clone(self.window.link());
        let listening = thread::Builder::new()
            .name("plugframe input method".to_owned())
            .spawn(move || {
                if let Err(error) = listen(&new, &link) {
                    // As on a desktop without one.
                    log::info!("{}", NoInputMethod(error));
                }
                link.send(Sent::Said(Said::Gone));
            });
        if let Err(error) = listening {
            log::warn!("{}", NoInputMethod(error));
        }
    }

    /// Gives `events` to egui, and has the window draw them.
    fn give(&self, events: Vec<egui::Event>) {
        if !events.is_empty() {
            self.input.borrow_mut().events.extend(events);
            self.window.request_redraw();
        }
    }

    /// Hands `pressed` to the input method while a field is typed in; it comes back from here where it is the editor's
    /// at once.
    pub(super) fn take_key(&self, pressed: Pressed) -> Option<Pressed> {
        let mut queue = self.queue.borrow_mut();
        let call = if self.told.get() {
            pressed
                .raw
                .as_ref()
                .and_then(|raw| self.ask(&pressed.key, raw))
        } else {
            None
        };
        if call.is_none() && queue.waiting.is_empty() {
            return Some(pressed);
        }
        queue.push(pressed, call);
        None
    }

    /// Asks the input method about `key`, which the display gave as `raw`.
    fn ask(&self, key: &KeyboardEvent, raw: &KeyPressEvent) -> Option<NonZeroU32> {
        let typed = match &key.key {
            Key::Character(text) => text.chars().next().map(keys::keysym),
            Key::Named(_) => None,
        };
        // A key that types nothing by itself, as a dead key, is known by its keysym alone.
        let keysym = typed.or_else(|| x11::current()?.keysym(raw))?;
        let mut state = u32::from(u16::from(raw.state));
        if key.state == KeyState::Up {
            state |= RELEASED;
        }
        self.call(&Call::Key(keysym, kernel_keycode(raw), state))
    }

    /// Takes what the input method said: the keys that are the editor's now, in order.
    pub(super) fn hear(&self, said: Said) -> Vec<Pressed> {
        match said {
            Said::Ready => self.window.request_redraw(),
            Said::Answered { call, took } => {
                if self.dropping.get() == Some(call) {
                    self.dropping.set(None);
                    self.composition.borrow_mut().started();
                }
                return self.queue.borrow_mut().answered(call, took);
            }
            Said::Committed(text) => {
                let events = self.composition.borrow_mut().changed(Some(text), None);
                self.give(events);
            }
            Said::Composes(text) => {
                let mut composition = self.composition.borrow_mut();
                let events = if text.is_empty() {
                    composition.ended()
                } else {
                    composition.changed(None, Some(text))
                };
                drop(composition);
                self.give(events);
            }
            Said::GaveBack { keycode, released } => {
                let key = self.queue.borrow_mut().gave_back(keycode, released);
                return key.into_iter().collect();
            }
            Said::Gone => return self.go_without(),
        }
        Vec::new()
    }

    /// The keys the input method kept too long, which it is given up for.
    pub(super) fn overdue(&self) -> Vec<Pressed> {
        let overdue = self
            .queue
            .borrow()
            .waiting
            .front()
            .is_some_and(|waiting| waiting.since.elapsed() > PATIENCE);
        if !overdue {
            return Vec::new();
        }
        log::warn!("the input method does not answer: the editor goes on without one");
        self.go_without()
    }

    /// Goes on without an input method, for as long as the window is open: the keys it has are the editor's.
    fn go_without(&self) -> Vec<Pressed> {
        if let Some(line) = &*self.line.borrow() {
            line.hang_up();
        }
        self.told.set(false);
        self.dropping.set(None);
        let events = self.composition.borrow_mut().ended();
        self.give(events);
        self.composition.borrow_mut().started();
        self.queue.borrow_mut().give_up()
    }

    /// Follows a frame's `ime`, egui's output for the field being typed in, with `pixels_per_point` the window's pixels
    /// in a point: drops a composition the field's focus left, tells the input method whether a field other than a
    /// password's is typed in, and where its cursor is.
    pub(crate) fn follow(&self, ime: Option<&IMEOutput>, pixels_per_point: f32) {
        let ime = ime.filter(|ime| ime.purpose != IMEPurpose::Password);
        if interrupts(ime) && self.composition.borrow_mut().interrupt() {
            self.dropping.set(self.call(&Call::Reset));
            if self.dropping.get().is_none() {
                self.composition.borrow_mut().started();
            }
        }
        let typed_in = ime.is_some();
        if typed_in {
            self.connect();
        }
        if typed_in != self.told.get() {
            let call = if typed_in {
                Call::FocusIn
            } else {
                Call::FocusOut
            };
            if self.call(&call).is_some() {
                self.told.set(typed_in);
                self.cursor.set(None);
            }
        }
        let (Some(ime), true) = (ime, self.told.get()) else {
            return;
        };
        let Some(corner) = super::view::origin_on_screen(&self.window) else {
            return;
        };
        let rect = (ime.cursor_rect * pixels_per_point).translate(corner.to_vec2());
        let cursor =
            [rect.min.x, rect.min.y, rect.width(), rect.height()].map(|at| at.round() as i32);
        if self.cursor.replace(Some(cursor)) != Some(cursor) {
            self.call(&Call::Cursor(cursor));
        }
    }
}

impl Drop for Composer {
    fn drop(&mut self) {
        if let Some(line) = &*self.line.borrow() {
            line.hang_up();
        }
    }
}

#[cfg(test)]
mod tests {
    use keyboard_types::Code;
    use x11rb::protocol::xproto::{KEY_PRESS_EVENT, KeyButMask};

    use super::*;

    fn pressed(text: &str, code: Code) -> Pressed {
        let raw = KeyPressEvent {
            response_type: KEY_PRESS_EVENT,
            detail: keys::keycode(code).expect("the key has a place"),
            sequence: 0,
            time: 0,
            root: 0,
            event: 0,
            child: 0,
            root_x: 0,
            root_y: 0,
            event_x: 0,
            event_y: 0,
            state: KeyButMask::default(),
            same_screen: true,
        };
        Pressed {
            key: KeyboardEvent {
                state: KeyState::Down,
                key: Key::Character(text.to_owned()),
                code,
                ..KeyboardEvent::default()
            },
            raw: Some(raw),
        }
    }

    fn call(serial: u32) -> NonZeroU32 {
        NonZeroU32::new(serial).expect("a call is numbered from 1")
    }

    fn keys_of(pressed: Vec<Pressed>) -> Vec<Key> {
        pressed.into_iter().map(|pressed| pressed.key.key).collect()
    }

    #[test]
    fn keys_reach_the_editor_in_the_order_typed_and_one_taken_types_nothing() {
        let mut queue = Queue::default();
        queue.push(pressed("g", Code::KeyG), Some(call(1)));
        queue.push(pressed("k", Code::KeyK), Some(call(2)));
        queue.push(pressed("x", Code::KeyX), None);
        assert_eq!(keys_of(queue.answered(call(2), false)), []);
        assert_eq!(
            keys_of(queue.answered(call(1), true)),
            [
                Key::Named(NamedKey::Process),
                Key::Character("k".to_owned()),
                Key::Character("x".to_owned()),
            ]
        );
        assert_eq!(keys_of(queue.answered(call(1), true)), []);
    }

    #[test]
    fn a_key_the_input_method_gives_back_types_once() {
        let mut queue = Queue::default();
        let kernel = |code| u32::from(keys::keycode(code).expect("the key has a place") - 8);
        queue.push(pressed(" ", Code::Space), Some(call(1)));
        assert!(queue.gave_back(kernel(Code::KeyA), false).is_none());
        assert!(queue.gave_back(kernel(Code::Space), false).is_some());
        queue.answered(call(1), true);
        assert!(queue.gave_back(kernel(Code::Space), true).is_none());
        assert!(queue.gave_back(kernel(Code::Space), false).is_some());
        assert!(queue.gave_back(kernel(Code::Space), false).is_none());
    }

    #[test]
    fn the_keys_of_an_input_method_given_up_are_the_editor_s() {
        let mut queue = Queue::default();
        queue.push(pressed("a", Code::KeyA), Some(call(1)));
        queue.push(pressed("b", Code::KeyB), Some(call(2)));
        assert_eq!(
            keys_of(queue.give_up()),
            [
                Key::Character("a".to_owned()),
                Key::Character("b".to_owned())
            ]
        );
    }

    #[test]
    fn a_text_is_read_as_ibus_gives_it_and_nothing_else_is() {
        let attached = std::collections::HashMap::<String, Value<'_>>::new();
        let text =
            |name: &'static str| Value::from((name, attached.clone(), "한", Value::from(0_u32)));
        assert_eq!(text_of(&text("IBusText")).as_deref(), Some("한"));
        assert_eq!(
            text_of(&Value::Value(Box::new(text("IBusText")))).as_deref(),
            Some("한")
        );
        assert_eq!(text_of(&text("IBusAttrList")), None);
        assert_eq!(text_of(&Value::from("한")), None);
    }
}
