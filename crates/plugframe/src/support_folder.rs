//! The plugin's folder among the user's application data, for the files it keeps of its own:
//! `~/Library/Application Support/<name>` on macOS, `%APPDATA%\<name>` on Windows.

use std::io;
use std::path::PathBuf;

/// The subfolder or file `entry` of the folder of the plugin named `name`, which may not exist yet.
///
/// # Errors
///
/// [`io::ErrorKind::NotFound`] when the environment does not name the user's application data: `HOME` on macOS,
/// `APPDATA` on Windows.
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
