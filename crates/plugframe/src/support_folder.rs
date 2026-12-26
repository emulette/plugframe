//! The plugin's folder among the user's application data, for the files it keeps of its own:
//! `~/Library/Application Support/<name>` on macOS, `%APPDATA%\<name>` on Windows, and
//! `$XDG_DATA_HOME/<name>` (by default `~/.local/share/<name>`) on Linux.

use std::io;
use std::path::{Component, Path, PathBuf};

use crate::errors::LeadsOut;

/// The subfolder or file `entry` of the folder of the plugin named `name`, which may not exist yet; the folder itself
/// for an empty `entry`.
///
/// `entry` is a relative path, through subfolders or not, and never leads out of the folder. A name the user typed, as
/// a preset's, may still hold a separator, which makes a subfolder: check it for one where each name is a file.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] for an `entry` or a `name` that is absolute, that has a root or, on Windows, a
/// drive or another prefix, as `\x` and `C:x` have, or that has a `..` component.
///
/// [`io::ErrorKind::NotFound`] when the environment does not name the user's application data: `HOME` on macOS,
/// `APPDATA` on Windows, and on Linux `XDG_DATA_HOME` as an absolute path or else `HOME`.
pub fn path(name: &str, entry: &str) -> io::Result<PathBuf> {
    for part in [name, entry] {
        if leads_out(part) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                LeadsOut(part.to_owned()),
            ));
        }
    }
    Ok(folder(name)?.join(entry))
}

/// Whether `part`, joined to a folder, may name something outside it.
fn leads_out(part: &str) -> bool {
    Path::new(part)
        .components()
        .any(|component| !matches!(component, Component::Normal(_) | Component::CurDir))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_leads_out_of_the_folder_is_refused_as_an_entry_and_as_a_name() {
        let mut refused = vec!["/", "/x", "..", "../x", "x/..", "x/../../y"];
        if cfg!(windows) {
            refused.extend([r"\x", "C:x", r"C:\x", r"x\..\y", r"\\server\share\x"]);
        }
        for part in refused {
            for joined in [path("Plugin", part), path(part, "x")] {
                assert_eq!(
                    joined.map_err(|error| error.kind()),
                    Err(io::ErrorKind::InvalidInput),
                    "{part:?}"
                );
            }
        }
    }

    #[test]
    fn a_relative_path_names_an_entry_of_the_folder_and_an_empty_one_the_folder() {
        let folder = path("Plugin", "").expect("the environment names the user's data");
        assert!(folder.ends_with("Plugin"));
        for entry in ["x", "x.preset", "Presets/x", "..x", "x..", "a...b"] {
            let joined = path("Plugin", entry).expect("the environment names the user's data");
            assert_eq!(joined, folder.join(entry));
            assert!(joined.starts_with(&folder), "{entry:?}");
        }
    }
}
