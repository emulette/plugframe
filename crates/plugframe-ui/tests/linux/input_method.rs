//! An input method on the desktop's bus, as IBus's portal is one, which takes the key A and commits a syllable for it.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use zbus::blocking::{Connection, MessageIterator};
use zbus::message::{Message, Type};
use zbus::zvariant::{ObjectPath, Value};

const PORTAL: &str = "org.freedesktop.portal.IBus";
const CONTEXT: &str = "/org/freedesktop/IBus/InputContext_1";

/// What it commits for the key A.
pub const SYLLABLE: &str = "한";

#[derive(Default)]
struct Shared {
    /// A field is typed in, as the editor told it last.
    focused: AtomicBool,
    /// How many keys pressed it was asked about.
    asked: AtomicUsize,
    /// It answers nothing it is asked about a key.
    hangs: AtomicBool,
    /// It keeps its answer about a key pressed until this is false again.
    thinks: Mutex<bool>,
    thought: Condvar,
    failed: Mutex<Option<zbus::Error>>,
}

/// The input method, which leaves the bus as it drops.
pub struct InputMethod {
    connection: Connection,
    shared: Arc<Shared>,
}

impl InputMethod {
    pub fn start() -> Self {
        let connection = Connection::session().expect("the test has a bus of its own");
        let shared = Arc::new(Shared::default());
        let messages = MessageIterator::from(&connection);
        connection
            .request_name(PORTAL)
            .expect("the bus has no other input method");
        thread::spawn({
            let (connection, shared) = (connection.clone(), Arc::clone(&shared));
            move || {
                for message in messages.map_while(Result::ok) {
                    if message.message_type() == Type::MethodCall
                        && let Err(error) = answer(&connection, &shared, &message)
                    {
                        *shared.failed.lock().expect("no thread panicked") = Some(error);
                    }
                }
            }
        });
        Self { connection, shared }
    }

    /// Whether a field of the editor is typed in with it.
    pub fn has_focus(&self) -> bool {
        let failed = self.shared.failed.lock().expect("no thread panicked");
        assert!(failed.is_none(), "{failed:?}");
        self.shared.focused.load(Ordering::SeqCst)
    }

    /// How many keys pressed the editor asked it about.
    pub fn asked(&self) -> usize {
        self.shared.asked.load(Ordering::SeqCst)
    }

    /// Has it keep its answers about keys pressed from now on, or give them.
    pub fn think(&self, thinks: bool) {
        *self.shared.thinks.lock().expect("no thread panicked") = thinks;
        self.shared.thought.notify_all();
    }

    /// Has it answer no more, or again.
    pub fn hang(&self, hangs: bool) {
        self.shared.focused.store(false, Ordering::SeqCst);
        self.shared.hangs.store(hangs, Ordering::SeqCst);
    }
}

impl Drop for InputMethod {
    fn drop(&mut self) {
        let _ = self.connection.clone().close();
    }
}

fn answer(connection: &Connection, shared: &Shared, call: &Message) -> zbus::Result<()> {
    /// A key let go, among the modifiers.
    const RELEASED: u32 = 1 << 30;
    let header = call.header();
    match header.member().map(|member| member.as_str()) {
        Some("CreateInputContext") => connection.reply(&header, &ObjectPath::try_from(CONTEXT)?),
        Some("ProcessKeyEvent") => {
            if shared.hangs.load(Ordering::SeqCst) {
                return Ok(());
            }
            let (keysym, _keycode, state): (u32, u32, u32) = call.body().deserialize()?;
            if state & RELEASED == 0 {
                shared.asked.fetch_add(1, Ordering::SeqCst);
                let thinks = shared.thinks.lock().expect("no thread panicked");
                let thought = shared.thought.wait_while(thinks, |thinks| *thinks);
                drop(thought.expect("no thread panicked"));
            }
            let takes = keysym == u32::from('a') && state & RELEASED == 0;
            if takes {
                let attached = std::collections::HashMap::<String, Value<'_>>::new();
                let text = Value::from(("IBusText", attached, SYLLABLE, Value::from(0_u32)));
                connection.emit_signal(
                    None::<&str>,
                    CONTEXT,
                    "org.freedesktop.IBus.InputContext",
                    "CommitText",
                    &(text,),
                )?;
            }
            connection.reply(&header, &takes)
        }
        Some(member) => {
            match member {
                "FocusIn" => shared.focused.store(true, Ordering::SeqCst),
                "FocusOut" => shared.focused.store(false, Ordering::SeqCst),
                _ => {}
            }
            connection.reply(&header, &())
        }
        None => Ok(()),
    }
}
