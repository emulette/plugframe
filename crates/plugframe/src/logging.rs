//! The plugin's log, for finding out why something went wrong where the host or the user is told only that it failed.
//!
//! Every format and host process writes to one file, `<name>.log` in `~/Library/Logs/<name>` on macOS,
//! `%LOCALAPPDATA%\<name>\Logs` on Windows and `$XDG_STATE_HOME/<name>/Logs` (by default
//! `~/.local/state/<name>/Logs`) on Linux, each line whole in one append, with the time, the process, the format and
//! the level. A line that finds the file over 1 MiB moves it aside to `<name>.old.log` first, replacing the one before,
//! so that a host left running does not fill the disk; a process whose file another moved aside goes on in the new
//! one. The audio thread does not log. Without a log file (no such folder, or one the host's sandbox keeps out),
//! nothing is logged.
//!
//! The plugin's own crate, the crates it names in `Plugin::LOG_CRATES` and plugframe's log from `info` up; other crates
//! only their warnings and errors.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use log::{Level, LevelFilter, Log, Metadata, Record};

use crate::panics;
use crate::plugin::Plugin;

const MAX_BYTES: u64 = 1024 * 1024;
const FRAMEWORK_TARGET: &str = "plugframe";
const TIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S%.3f";

static LOGGER: OnceLock<Option<FileLogger>> = OnceLock::new();

struct FileLogger {
    folder: PathBuf,
    file_name: String,
    old_file_name: String,
    /// The file the lines go to: the one at the log's path when it was last looked at.
    file: Mutex<File>,
    /// The host process and its id, and the format.
    source: String,
    /// The names of the crates whose lines are logged from `info` up: the plugin's and those it names.
    own_targets: Vec<String>,
}

/// Starts logging for this process to the log of `P`, loaded as `format`: the plugin's crate and `P::LOG_CRATES` log
/// from `info` up. Later calls do nothing.
pub fn init<P: Plugin>(format: &str) {
    let type_name = std::any::type_name::<P>();
    let own_crate = type_name.split("::").next().unwrap_or(type_name);
    let mut crates = vec![own_crate];
    crates.extend_from_slice(P::LOG_CRATES);
    start_with_crates(P::NAME, P::VERSION, &crates, format);
}

/// Starts logging for this process to the log named `name`, without a plugin, as a standalone app of the plugin's does
/// to share its log: `own_crate` (`env!("CARGO_CRATE_NAME")`) is the crate whose lines are logged from `info` up, and
/// `source` names what logs, where a plugin names its format, as `App`. Later calls, and `init`'s, do nothing.
pub fn start(name: &str, version: &str, own_crate: &str, source: &str) {
    start_with_crates(name, version, &[own_crate], source);
}

/// `start` for an app whose lines come from several crates of its own: each of `crates` (`env!("CARGO_CRATE_NAME")` of
/// each) is logged from `info` up.
pub fn start_with_crates(name: &str, version: &str, crates: &[&str], source: &str) {
    let logger = LOGGER.get_or_init(|| open(name, source, crates));
    if let Some(logger) = logger
        && log::set_logger(logger).is_ok()
    {
        log::set_max_level(LevelFilter::Info);
        panics::log_panics();
        log::info!("{name} {version} loaded");
    }
}

fn open(name: &str, format: &str, own_targets: &[&str]) -> Option<FileLogger> {
    open_in(folder(name)?, name, format, own_targets)
}

#[cfg(target_os = "macos")]
fn folder(name: &str) -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("HOME")?)
            .join("Library/Logs")
            .join(name),
    )
}

#[cfg(windows)]
fn folder(name: &str) -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join(name)
            .join("Logs"),
    )
}

#[cfg(target_os = "linux")]
fn folder(name: &str) -> Option<PathBuf> {
    Some(
        crate::support_folder::base("XDG_STATE_HOME", ".local/state")?
            .join(name)
            .join("Logs"),
    )
}

/// The logger of the log in `folder`.
fn open_in(folder: PathBuf, name: &str, format: &str, own_targets: &[&str]) -> Option<FileLogger> {
    fs::create_dir_all(&folder).ok()?;
    let file_name = format!("{name}.log");
    let old_file_name = format!("{name}.old.log");
    let file = append(&folder, &file_name, &old_file_name)?;
    let process = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    Some(FileLogger {
        folder,
        file_name,
        old_file_name,
        file: Mutex::new(file),
        source: format!("{process}[{}] {format}", std::process::id()),
        own_targets: own_targets
            .iter()
            .map(|&target| target.to_owned())
            .collect(),
    })
}

/// The log file in `folder`, opened to append; first moved aside when it is over `MAX_BYTES`. Another process may have
/// moved it a moment ago; then this one appends to the new file.
fn append(folder: &Path, file_name: &str, old_file_name: &str) -> Option<File> {
    let path = folder.join(file_name);
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > MAX_BYTES) {
        let _ = fs::rename(&path, folder.join(old_file_name));
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Whether `file` is the file at `path` and not over `MAX_BYTES`.
fn current(file: &File, path: &Path) -> bool {
    match (file.metadata(), fs::metadata(path)) {
        (Ok(own), Ok(at_path)) => same_file(&own, &at_path) && at_path.len() <= MAX_BYTES,
        _ => false,
    }
}

/// Whether two files' metadata are of one file: the same device and inode.
#[cfg(unix)]
fn same_file(one: &fs::Metadata, other: &fs::Metadata) -> bool {
    one.dev() == other.dev() && one.ino() == other.ino()
}

/// Whether two files' metadata are of one file: created at the same moment, as a file moved aside and the new one at
/// its path are not. Windows gives no file identity through the standard library.
#[cfg(windows)]
fn same_file(one: &fs::Metadata, other: &fs::Metadata) -> bool {
    matches!((one.created(), other.created()), (Ok(one), Ok(other)) if one == other)
}

impl Log for FileLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        let target = metadata.target();
        self.own_targets
            .iter()
            .any(|own| target.starts_with(own.as_str()))
            || target.starts_with(FRAMEWORK_TARGET)
            || metadata.level() <= Level::Warn
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} {} {} {}\n",
            jiff::ZonedDateTime::now().strftime(TIME_FORMAT),
            self.source,
            record.level(),
            record.args()
        );
        // A logger a panic left holding the file logs no more.
        let Ok(mut file) = self.file.lock() else {
            return;
        };
        if !current(&file, &self.folder.join(&self.file_name))
            && let Some(appended) = append(&self.folder, &self.file_name, &self.old_file_name)
        {
            *file = appended;
        }
        // A line the log cannot take is lost: there is nowhere else to say so.
        let _ = file.write_all(line.as_bytes());
    }

    fn flush(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_crates_log_only_their_warnings() {
        let folder = std::env::temp_dir().join(format!("plugframe-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let logger = open_in(folder.clone(), "Test", "test", &["own_plugin", "own_ui"])
            .expect("the test's log folder can be made");
        let lines = [
            (Level::Info, "own_plugin::dsp", "own"),
            (Level::Info, "own_ui::meter", "named"),
            (Level::Info, "plugframe::wrapper", "framework"),
            (Level::Warn, "baseview", "other"),
            (Level::Info, "baseview", "chatter"),
        ];
        for (level, target, text) in lines {
            logger.log(
                &Record::builder()
                    .level(level)
                    .target(target)
                    .args(format_args!("{text}"))
                    .build(),
            );
        }
        let logged =
            fs::read_to_string(folder.join("Test.log")).expect("the test's log was written");
        assert!(logged.contains("INFO own"));
        assert!(logged.contains("INFO named"));
        assert!(logged.contains("INFO framework"));
        assert!(logged.contains("WARN other"));
        assert!(!logged.contains("chatter"));
        let _ = fs::remove_dir_all(&folder);
    }
}
