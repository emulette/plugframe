//! Files dragged out of the editor on Linux: the source of an X11 drag and drop (XDND), on a thread and a connection of
//! its own, which goes on whether or not the editor's window stays open. `xdnd` has what it says; this module has the
//! display it says it on.
//!
//! The editor's window has the pointer since the press, and the display lets no other program take it: the source asks
//! the display again and again where it is and whether its button is held.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::errors::{ReplyError, ReplyOrIdError};
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, KeyButMask,
    PropMode, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, SelectionRequestEvent, Timestamp,
    Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::dialogs::uri_of;
use super::errors::NoDisplay;
use super::x11;
use crate::errors::DragNotStarted;
use crate::xdnd::{self, Ids, Kind, Message, Source, Target};

/// How often the source looks where the pointer is: about once a frame of a fast screen.
const LOOK: Duration = Duration::from_millis(10);

/// How long a target may take from the release on to answer, and to fetch the files' names, before the drag ends
/// without it.
const ANSWER: Duration = Duration::from_secs(5);

/// The most windows one in the other that are looked through for one that takes part.
const DEEPEST: usize = 32;

/// Whether a drag goes on: the display has one pointer, and one owner of what is dragged.
static DRAGGING: AtomicBool = AtomicBool::new(false);

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        TARGETS,
        URI_LIST: b"text/uri-list",
        XdndActionCopy,
        XdndAware,
        XdndDrop,
        XdndEnter,
        XdndFinished,
        XdndLeave,
        XdndPosition,
        XdndProxy,
        XdndSelection,
        XdndStatus,
    }
}

/// The one drag that goes on, until it is dropped, as its thread ends however it does.
struct OneDrag;

impl OneDrag {
    fn begin() -> Option<Self> {
        // A guard constructed on refusal would release the active drag when dropped.
        if DRAGGING.swap(true, Ordering::AcqRel) {
            None
        } else {
            Some(Self)
        }
    }
}

impl Drop for OneDrag {
    fn drop(&mut self) {
        DRAGGING.store(false, Ordering::Release);
    }
}

/// Whether a mouse button is held.
pub(crate) fn is_held() -> bool {
    x11::current()
        .and_then(|display| display.pointer(None))
        .is_some_and(|pointer| pointer.pressed)
}

/// Starts a drag of `files` on a thread of its own, and returns; nothing while another goes on. Logged where it does not
/// start, or fails later.
pub(crate) fn run(files: &[PathBuf]) {
    let Some(drag) = OneDrag::begin() else {
        return;
    };
    let uris = uri_list(files);
    let started = thread::Builder::new()
        .name("plugframe drag".to_owned())
        .spawn(move || {
            let _drag = drag;
            if let Err(error) = Dragged::new(uris).and_then(|dragged| dragged.run()) {
                log::error!("{}", DragNotStarted(error));
            }
        });
    if let Err(error) = started {
        log::error!("{}", DragNotStarted(error));
    }
}

/// `files` as a `text/uri-list` names them, a line each.
fn uri_list(files: &[PathBuf]) -> String {
    files
        .iter()
        .filter_map(|file| uri_of(file))
        .map(|uri| uri + "\r\n")
        .collect()
}

type Failed = Box<dyn std::error::Error + Send + Sync>;

/// The source's connection and its window, which is never shown.
struct Dragged {
    connection: RustConnection,
    root: Window,
    window: Window,
    atoms: Atoms,
    uris: String,
}

impl Dragged {
    fn new(uris: String) -> Result<Self, Failed> {
        let (connection, screen) = RustConnection::connect(None).map_err(NoDisplay)?;
        let root = connection.setup().roots[screen].root;
        let atoms = Atoms::new(&connection)?.reply()?;
        let window = Self::own_window(&connection, root)?;
        Ok(Self {
            connection,
            root,
            window,
            atoms,
            uris,
        })
    }

    fn own_window(connection: &RustConnection, root: Window) -> Result<Window, ReplyOrIdError> {
        let window = connection.generate_id()?;
        connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )?
            .check()?;
        Ok(window)
    }

    /// Drags until the target has the files, or the drag ends without one.
    fn run(self) -> Result<(), Failed> {
        let time = self.time()?;
        self.connection
            .set_selection_owner(self.window, self.atoms.XdndSelection, time)?
            .check()?;
        let mut source = Source::new(Ids {
            window: self.window,
            uri_list: self.atoms.URI_LIST,
            copy: self.atoms.XdndActionCopy,
            time,
        });
        let mut released = None;
        while !source.is_over() {
            while let Some(event) = self.connection.poll_for_event()? {
                self.take(&event, &mut source)?;
            }
            if source.is_dragging() {
                let pointer = self.connection.query_pointer(self.root)?.reply()?;
                let target = if pointer.same_screen {
                    self.target((pointer.root_x, pointer.root_y), pointer.child)?
                } else {
                    None
                };
                let held = pointer.mask.contains(KeyButMask::BUTTON1);
                self.send(&source.look((pointer.root_x, pointer.root_y), target, held))?;
            } else if released.get_or_insert_with(Instant::now).elapsed() > ANSWER {
                self.send(&source.give_up())?;
            }
            self.connection.flush()?;
            #[expect(
                clippy::disallowed_methods,
                reason = "a poll: the display says nothing of the pointer as it moves"
            )]
            thread::sleep(LOOK);
        }
        // The display has the last message before the connection closes.
        self.connection.sync()?;
        Ok(())
    }

    /// The display's time now, which it says of a change: here of the source's own window, by nothing.
    fn time(&self) -> Result<Timestamp, Failed> {
        self.connection
            .change_property8(
                PropMode::APPEND,
                self.window,
                self.atoms.XdndSelection,
                AtomEnum::STRING,
                &[],
            )?
            .check()?;
        loop {
            if let Event::PropertyNotify(change) = self.connection.wait_for_event()? {
                return Ok(change.time);
            }
        }
    }

    /// Takes what the display brings: a target's answers, and who asks for the files.
    fn take(&self, event: &Event, source: &mut Source) -> Result<(), Failed> {
        match event {
            Event::ClientMessage(message) if message.format == 32 => {
                let [window, flags, ..] = message.data.as_data32();
                if message.type_ == self.atoms.XdndStatus {
                    self.send(&source.status(window, flags))?;
                } else if message.type_ == self.atoms.XdndFinished {
                    source.finished(window);
                }
            }
            Event::SelectionRequest(request) => self.answer(request)?,
            // Another program drags something.
            Event::SelectionClear(_) => self.send(&source.give_up())?,
            // A window that went meanwhile takes no message: the pointer is over another by the next look.
            _ => {}
        }
        Ok(())
    }

    fn send(&self, messages: &[Message]) -> Result<(), Failed> {
        for message in messages {
            let kind = match message.kind {
                Kind::Enter => self.atoms.XdndEnter,
                Kind::Position => self.atoms.XdndPosition,
                Kind::Leave => self.atoms.XdndLeave,
                Kind::Drop => self.atoms.XdndDrop,
            };
            self.connection.send_event(
                false,
                message.to,
                EventMask::NO_EVENT,
                ClientMessageEvent::new(32, message.window, kind, message.data),
            )?;
        }
        Ok(())
    }

    /// Gives who asks for what is dragged the types it comes in, or the files; nothing for another type.
    fn answer(&self, request: &SelectionRequestEvent) -> Result<(), Failed> {
        // An older program names no property, and takes the answer in one named as the type.
        let property = if request.property == x11rb::NONE {
            request.target
        } else {
            request.property
        };
        let known = request.selection == self.atoms.XdndSelection;
        let given = if known && request.target == self.atoms.TARGETS {
            self.connection.change_property32(
                PropMode::REPLACE,
                request.requestor,
                property,
                AtomEnum::ATOM,
                &[self.atoms.TARGETS, self.atoms.URI_LIST],
            )?;
            property
        } else if known && request.target == self.atoms.URI_LIST {
            self.connection.change_property8(
                PropMode::REPLACE,
                request.requestor,
                property,
                self.atoms.URI_LIST,
                self.uris.as_bytes(),
            )?;
            property
        } else {
            x11rb::NONE
        };
        self.connection.send_event(
            false,
            request.requestor,
            EventMask::NO_EVENT,
            SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: request.time,
                requestor: request.requestor,
                selection: request.selection,
                target: request.target,
                property: given,
            },
        )?;
        Ok(())
    }

    /// The window at `at` on the screen that takes part, from `top`, the screen's own window there, inwards: a window
    /// manager's frame takes no part, and the program's in it does. Where none does, the desktop behind may.
    fn target(&self, at: (i16, i16), top: Window) -> Result<Option<Target>, Failed> {
        let mut window = top;
        for _ in 0..DEEPEST {
            if window == x11rb::NONE {
                break;
            }
            if let Some(target) = self.taking_part(window)? {
                return Ok(Some(target));
            }
            let inside = self
                .connection
                .translate_coordinates(self.root, window, at.0, at.1)?;
            window = there(inside.reply())?.map_or(x11rb::NONE, |inside| inside.child);
        }
        self.taking_part(self.root)
    }

    /// `window` as a target, or the one it names to take its messages; none where it takes no part.
    fn taking_part(&self, window: Window) -> Result<Option<Target>, Failed> {
        let proxy = |window| {
            let named = self.values(window, self.atoms.XdndProxy, AtomEnum::WINDOW)?;
            Ok::<_, Failed>(named.first().copied())
        };
        // One left behind by a program that went names a window that does not name itself.
        let to = match proxy(window)? {
            Some(named) if proxy(named)? == Some(named) => named,
            _ => window,
        };
        let aware = self.values(to, self.atoms.XdndAware, AtomEnum::ANY)?;
        Ok(xdnd::version(&aware).map(|version| Target {
            window,
            to,
            version,
        }))
    }

    /// The first of the values of `property` of `window`; empty where it has none, or is no window.
    fn values(&self, window: Window, property: Atom, kind: AtomEnum) -> Result<Vec<u32>, Failed> {
        let reply = self
            .connection
            .get_property(false, window, property, kind, 0, 1)?
            .reply();
        Ok(there(reply)?
            .and_then(|reply| Some(reply.value32()?.collect()))
            .unwrap_or_default())
    }
}

/// `reply`, or none where the display refused it, as of a window that closed meanwhile; an error where the display is
/// gone.
fn there<T>(reply: Result<T, ReplyError>) -> Result<Option<T>, Failed> {
    match reply {
        Ok(reply) => Ok(Some(reply)),
        Err(ReplyError::X11Error(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_drag_leaves_the_first_one_in_charge() {
        let first = OneDrag::begin().unwrap();
        assert!(OneDrag::begin().is_none());
        assert!(OneDrag::begin().is_none());
        drop(first);
        assert!(OneDrag::begin().is_some());
    }

    #[test]
    fn a_uri_list_has_a_line_for_each_file() {
        let files = ["/a b.wav", "/c.mid"].map(PathBuf::from);
        assert_eq!(uri_list(&files), "file:///a%20b.wav\r\nfile:///c.mid\r\n");
    }
}
