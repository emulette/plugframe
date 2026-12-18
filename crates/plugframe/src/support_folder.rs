//! The plugin's folder among the user's application data, for the files it keeps of its own:
//! `~/Library/Application Support/<name>` on macOS, `%APPDATA%\<name>` on Windows, and
//! `$XDG_DATA_HOME/<name>` (by default `~/.local/share/<name>`) on Linux.

use std::io;
use std::path::PathBuf;

/// The subfolder or file `entry` of the folder of the plugin named `name`, which may not exist yet.
///
/// # Errors
///
/// [`io::ErrorKind::NotFound`] when the environment does not name the user's application data: `HOME` on macOS,
/// `APPDATA` on Windows, and on Linux `XDG_DATA_HOME` as an absolute path or else `HOME`.
pub fn path(name: &str, entry: &str) -> io::Result<PathBuf> {
    Ok(folder(name)?.join(entry))
}

#[cfg(target_os = "macos")]
fn folder(name: &str) -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or(io::ErrorKind::NotFound)?;
    Ok(PathBuf::from(home)
        .join("Library/Application Support")
        .join(name))
}

#[cfg(windows)]
fn folder(name: &str) -> io::Result<PathBuf> {
    let data = std::env::var_os("APPDATA").ok_or(io::ErrorKind::NotFound)?;
    Ok(PathBuf::from(data).join(name))
}

#[cfg(target_os = "linux")]
fn folder(name: &str) -> io::Result<PathBuf> {
    let data = base("XDG_DATA_HOME", ".local/share").ok_or(io::ErrorKind::NotFound)?;
    Ok(data.join(name))
}

/// The XDG base folder that `variable` names, or `fallback` under `HOME` when it is unset, empty
/// or relative, which the XDG base directory specification says to ignore.
#[cfg(target_os = "linux")]
pub(crate) fn base(variable: &str, fallback: &str) -> Option<PathBuf> {
    let named = std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    named.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(fallback)))
}
