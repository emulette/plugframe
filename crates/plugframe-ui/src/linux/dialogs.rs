//! The desktop's dialogs, which its portal (`xdg-desktop-portal`) opens for the editor over D-Bus, its trash, its file
//! manager, and a web address in the user's browser. A dialog runs on the desktop's side; the main thread waits for it, the host's windows with it, while
//! the editor's own still draw. X11 has no message box of its own: the editor draws one.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, percent_encode};
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::{Fd, OwnedObjectPath, OwnedValue, Value};

use super::errors::{FileManagerNotOpened, LinkNotOpened};
use super::message;
use super::window;
use crate::errors::TrashError;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const DESKTOP: &str = "/org/freedesktop/portal/desktop";

/// The bytes of a path a `file` URI writes as they are not.
const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

type Options = HashMap<&'static str, Value<'static>>;

/// Asks in a save dialog opened on `folder`, or where the desktop opens it without one, titled `message`, its button
/// `prompt`, showing files of `extension`, named as `suggested` at first, and returns the path chosen, which ends in
/// `extension`. A name without it gets it, one that ends in another type's extension included, and the dialog asks
/// before replacing the file of the name it saves. An empty `extension` saves any name as typed.
pub fn save_path(
    folder: Option<&Path>,
    suggested: &str,
    extension: &str,
    message: &str,
    prompt: &str,
) -> Option<PathBuf> {
    let mut folder = folder.map(Path::to_owned);
    let mut name = with_extension(Path::new(suggested), extension);
    loop {
        let mut options = options(folder.as_deref(), prompt);
        options.insert("current_name", name.to_string_lossy().into_owned().into());
        if !extension.is_empty() {
            let filter = (
                format!("*.{extension}"),
                vec![(0_u32, format!("*.{extension}"))],
            );
            options.insert("filters", vec![filter].into());
        }
        let chosen = choose("SaveFile", message, options).into_iter().next()?;
        let path = with_extension(&chosen, extension);
        // The dialog asked about the name typed alone: it asks about the file that name becomes once more.
        if path == chosen || !path.exists() {
            return Some(path);
        }
        folder = path.parent().map(Path::to_owned);
        name = PathBuf::from(path.file_name()?);
    }
}

/// `path` ending in `extension`, added to it where it ends in another or in none, in whichever case it is written.
fn with_extension(path: &Path, extension: &str) -> PathBuf {
    let ending = format!(".{extension}").to_lowercase();
    if extension.is_empty() || path.to_string_lossy().to_lowercase().ends_with(&ending) {
        return path.to_owned();
    }
    let mut path = path.as_os_str().to_owned();
    path.push(".");
    path.push(extension);
    path.into()
}

/// Asks in an open dialog opened on `folder`, or where the desktop opens it without one, titled `message`, its button
/// `prompt`, for one file, and returns its path.
pub fn open_path(folder: Option<&Path>, message: &str, prompt: &str) -> Option<PathBuf> {
    choose("OpenFile", message, options(folder, prompt))
        .into_iter()
        .next()
}

/// Asks in an open dialog opened on `folder`, or where the desktop opens it without one, titled `message`, its button
/// `prompt`, for files, or for folders if `folders`, as many as wanted, and returns their paths; none when the dialog
/// is cancelled.
pub fn open_paths(
    folder: Option<&Path>,
    message: &str,
    prompt: &str,
    folders: bool,
) -> Vec<PathBuf> {
    let mut options = options(folder, prompt);
    options.insert("multiple", true.into());
    options.insert("directory", folders.into());
    choose("OpenFile", message, options)
}

/// What every dialog is asked with: the `folder` it opens on, and its button's `prompt`.
fn options(folder: Option<&Path>, prompt: &str) -> Options {
    let mut options = Options::from([("accept_label", prompt.to_owned().into())]);
    if let Some(folder) = folder {
        // The portal takes a path as bytes that end in a zero.
        let mut bytes = folder.as_os_str().as_bytes().to_vec();
        bytes.push(0);
        options.insert("current_folder", bytes.into());
    }
    options
}

/// Opens the portal's dialog `kind`, titled `title`, over the editor's window, and waits until the user is done with
/// it: the paths chosen; none for a dialog cancelled, or one that did not open, which is logged.
fn choose(kind: &'static str, title: &str, options: Options) -> Vec<PathBuf> {
    let parent = window::front().map_or_else(String::new, |window| format!("x11:{window:x}"));
    let title = title.to_owned();
    waited_for(move || ask(kind, &parent, &title, &options))
        .unwrap_or_else(|| Err(zbus::Error::Unsupported))
        .unwrap_or_else(|error| {
            log::error!("the desktop's file dialog did not open: {error}");
            Vec::new()
        })
}

/// What `run` gives, run on a thread of its own, while the main thread runs the editor's windows, which take no input;
/// none where it did not run to its end.
fn waited_for<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let done = window::waking();
    thread::Builder::new()
        .name("plugframe dialog".to_owned())
        .spawn(move || {
            // The main thread takes it, or went.
            let _ = sender.send(run());
            done();
        })
        .ok()?;
    let mut given = None;
    window::wait_alone(None, || match receiver.try_recv() {
        Ok(ran) => {
            given = Some(ran);
            false
        }
        Err(TryRecvError::Empty) => true,
        Err(TryRecvError::Disconnected) => false,
    });
    given
}

/// Has the portal open the dialog `kind`, and waits for its answer: the paths chosen.
fn ask(kind: &str, parent: &str, title: &str, options: &Options) -> zbus::Result<Vec<PathBuf>> {
    let connection = Connection::session()?;
    let messages = MessageIterator::from(&connection);
    for rule in [
        "type='signal',interface='org.freedesktop.portal.Request',member='Response'".to_owned(),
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
    let reply = connection.call_method(
        Some(PORTAL),
        DESKTOP,
        Some("org.freedesktop.portal.FileChooser"),
        kind,
        &(parent, title, options),
    )?;
    let request: OwnedObjectPath = reply.body().deserialize()?;
    let mut opened = false;
    for message in messages {
        let message = message?;
        let header = message.header();
        opened |= header.reply_serial().is_some()
            && header.reply_serial() == reply.header().reply_serial();
        if message.message_type() != Type::Signal {
            continue;
        }
        match header.member().map(|member| member.as_str()) {
            Some("Response") if header.path().is_some_and(|path| *path == *request) => {
                let (_answer, results): (u32, HashMap<String, OwnedValue>) =
                    message.body().deserialize()?;
                return Ok(paths(&results));
            }
            // The portal went with its dialog. It may have come just before, to open it.
            Some("NameOwnerChanged") if opened => return Ok(Vec::new()),
            _ => {}
        }
    }
    Ok(Vec::new())
}

/// The files the portal's `results` name; one that is not of this machine's file system is none.
fn paths(results: &HashMap<String, OwnedValue>) -> Vec<PathBuf> {
    let Some(Value::Array(uris)) = results.get("uris").map(|uris| &**uris) else {
        return Vec::new();
    };
    uris.iter()
        .filter_map(|uri| match uri {
            Value::Str(uri) => path_of(uri),
            _ => None,
        })
        .collect()
}

/// The path of the `file` URI `uri`.
fn path_of(uri: &str) -> Option<PathBuf> {
    let path = uri.strip_prefix("file://")?;
    path.starts_with('/').then(|| {
        PathBuf::from(std::ffi::OsString::from_vec(
            percent_decode_str(path).collect(),
        ))
    })
}

/// The `file` URI of `path`; none for one that is not absolute.
pub(super) fn uri_of(path: &Path) -> Option<String> {
    path.is_absolute().then(|| {
        format!(
            "file://{}",
            percent_encode(path.as_os_str().as_bytes(), ESCAPED)
        )
    })
}

/// Moves the file at `path` to the desktop's trash, from where it can be put back.
///
/// # Errors
///
/// When the file was not moved: [`TrashError::Link`] for a link, [`TrashError::File`] for a file that does not open to
/// be written, or else [`TrashError::System`], as for a file on a drive without a trash.
pub fn trash(path: &Path) -> Result<(), TrashError> {
    let path = path.to_owned();
    waited_for(move || move_to_trash(&path)).unwrap_or_else(|| {
        Err(TrashError::System(
            "the desktop's trash was not asked".to_owned(),
        ))
    })
}

fn move_to_trash(path: &Path) -> Result<(), TrashError> {
    const TRASHED: u32 = 1;
    // The portal moves the file that is open, which for a link is the one it leads to.
    if path
        .symlink_metadata()
        .map_err(TrashError::File)?
        .is_symlink()
    {
        return Err(TrashError::Link);
    }
    // Open to write, as only who may change a file may trash it.
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(TrashError::File)?;
    let asked = || -> zbus::Result<u32> {
        let connection = Connection::session()?;
        let reply = connection.call_method(
            Some(PORTAL),
            DESKTOP,
            Some("org.freedesktop.portal.Trash"),
            "TrashFile",
            &(Fd::from(&file),),
        )?;
        let answer: u32 = reply.body().deserialize()?;
        Ok(answer)
    };
    match asked() {
        Ok(TRASHED) => Ok(()),
        Ok(_) => Err(TrashError::System(
            "the desktop did not move the file to the trash".to_owned(),
        )),
        Err(error) => Err(TrashError::System(format!(
            "the desktop's trash does not answer: {error}"
        ))),
    }
}

/// Shows `folder` in the file manager.
pub fn show_folder(folder: &Path) {
    show("ShowFolders", folder, folder);
}

/// Shows the file at `path` in the file manager, selected.
pub fn reveal(path: &Path) {
    show("ShowItems", path, path.parent().unwrap_or(path));
}

/// Has the desktop's file manager do `what` with `path`, or open `folder` where it knows no such thing, without waiting
/// for it.
fn show(what: &'static str, path: &Path, folder: &Path) {
    let Some(uri) = uri_of(path) else {
        log::warn!("only a full path shows in the file manager");
        return;
    };
    let folder = folder.to_owned();
    let shown = thread::Builder::new()
        .name("plugframe file manager".to_owned())
        .spawn(move || {
            let shown = Connection::session().and_then(|connection| {
                connection.call_method(
                    Some("org.freedesktop.FileManager1"),
                    "/org/freedesktop/FileManager1",
                    Some("org.freedesktop.FileManager1"),
                    what,
                    &([uri], ""),
                )
            });
            if shown.is_ok() {
                return;
            }
            if let Err(error) = open(folder.as_os_str()) {
                log::warn!("{}", FileManagerNotOpened(error));
            }
        });
    if let Err(error) = shown {
        log::warn!("{}", FileManagerNotOpened(error));
    }
}

/// Opens the web address `url` in the user's browser, without waiting for it; whether the desktop is asked to.
pub(crate) fn open_url(url: &str) -> bool {
    let url = url.to_owned();
    thread::Builder::new()
        .name("plugframe browser".to_owned())
        .spawn(move || match open(OsStr::new(&url)) {
            Ok(status) if status.success() => {}
            Ok(status) => log::warn!("{}", LinkNotOpened(status)),
            Err(error) => log::warn!("{}", LinkNotOpened(error)),
        })
        .is_ok()
}

/// Has the desktop open `what`, a path or an address, with the program the user chose for it.
fn open(what: &OsStr) -> io::Result<ExitStatus> {
    Command::new("xdg-open")
        .arg(what)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
}

/// Tells the user `message`, with `detail` under it, and waits until they close the message box. The log takes the
/// message only: the detail may name the user's files.
pub fn alert(message: &str, detail: &str) {
    log::warn!("{message}");
    message::show(message, detail);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_saved_ends_in_its_extension_once() {
        for (name, extension, saved) in [
            ("take", "wav", "take.wav"),
            ("take.WAV", "wav", "take.WAV"),
            ("take.mp3", "wav", "take.mp3.wav"),
            ("take.tar.gz", "tar.gz", "take.tar.gz"),
            ("take.mp3", "", "take.mp3"),
        ] {
            assert_eq!(with_extension(Path::new(name), extension), Path::new(saved));
        }
    }

    #[test]
    fn a_path_comes_back_from_its_uri_whatever_its_bytes() {
        let path = PathBuf::from(std::ffi::OsString::from_vec(
            b"/a b/\xED\x95\x9C#%?/\xFF.wav".to_vec(),
        ));
        let uri = uri_of(&path).expect("the path is absolute");
        assert_eq!(uri, "file:///a%20b/%ED%95%9C%23%25%3F/%FF.wav");
        assert_eq!(path_of(&uri), Some(path));
        assert_eq!(uri_of(Path::new("a.wav")), None);
    }

    #[test]
    fn a_link_and_a_file_that_does_not_open_are_not_given_to_the_desktop() {
        let path = |name: &str| {
            let name = format!("plugframe-trash-{name}-{}", std::process::id());
            std::env::temp_dir().join(name)
        };
        let (link, missing) = (path("link"), path("missing"));
        std::os::unix::fs::symlink(&missing, &link)
            .expect("the system's temporary folder can be written");
        let refused = move_to_trash(&link);
        std::fs::remove_file(&link).expect("the system's temporary folder can be written");
        assert!(matches!(refused, Err(TrashError::Link)));
        assert!(matches!(
            move_to_trash(&missing),
            Err(TrashError::File(error)) if error.kind() == io::ErrorKind::NotFound
        ));
    }

    #[test]
    fn a_uri_of_another_machine_or_kind_is_no_path() {
        assert_eq!(path_of("file://server/a.wav"), None);
        assert_eq!(path_of("https://example.com/a.wav"), None);
    }

    #[test]
    fn the_portal_s_answer_without_files_names_none() {
        assert!(paths(&HashMap::new()).is_empty());
        let wrong = HashMap::from([("uris".to_owned(), OwnedValue::from(1_u32))]);
        assert!(paths(&wrong).is_empty());
    }
}
