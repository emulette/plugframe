//! The host survey's log: what the adapters receive from a host, raw, before plugframe turns it into its own types.
//!
//! This module lives on the temporary `host-survey` branch only, which is never merged. Every line names the instance
//! by its address and the thread it came on, so that one host session's log answers the
//! checks of muzium-docs' `audio/plugframe/HOST_SURVEY.md`. Lines from the audio thread are written only when what they
//! show changes, which keeps them rare enough for a check, though not for a release.

use std::fmt::Arguments;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

/// The thread the caller is on: `main`, or the thread's id.
pub fn thread() -> String {
    if is_main() {
        "main".to_owned()
    } else {
        format!("{:?}", std::thread::current().id())
    }
}

#[cfg(target_os = "macos")]
fn is_main() -> bool {
    unsafe extern "C" {
        fn pthread_main_np() -> std::ffi::c_int;
    }
    // SAFETY: `pthread_main_np` takes nothing and only reads the calling thread's state.
    unsafe { pthread_main_np() != 0 }
}

#[cfg(not(target_os = "macos"))]
fn is_main() -> bool {
    false
}

/// Whether survey lines are logged: a process with no log, as a test's, makes nothing of them, and so allocates nothing
/// on the audio thread.
pub fn enabled() -> bool {
    log::log_enabled!(target: "plugframe::survey", log::Level::Info)
}

/// The survey's own log, `~/Library/Logs/plugframe survey/survey.log`, which is never moved aside: a host session's
/// lines all stay, however many the plugin's log takes.
static FILE: Mutex<Option<File>> = Mutex::new(None);

fn file() -> Option<File> {
    let folder = PathBuf::from(std::env::var_os("HOME")?).join("Library/Logs/plugframe survey");
    fs::create_dir_all(&folder).ok()?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("survey.log"))
        .ok()
}

/// Logs one survey line for the instance at `instance`, as `format`, in the survey's own log: the time, the process,
/// the format, the instance, the thread and `what`.
pub fn line(format: &str, instance: usize, what: Arguments<'_>) {
    if !enabled() {
        return;
    }
    write(format, instance, what);
}

/// Logs one survey line as [`line`] does, with no log installed too: a host's scanner can call a factory before any
/// plugin, and so before the log, exists. Never on the audio thread.
pub fn line_without_log(format: &str, instance: usize, what: Arguments<'_>) {
    write(format, instance, what);
}

fn write(format: &str, instance: usize, what: Arguments<'_>) {
    let process = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    let text = format!(
        "{} {process}[{}] {format} {instance:#x} [{}] {what}\n",
        jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S%.3f"),
        std::process::id(),
        thread()
    );
    let Ok(mut held) = FILE.lock() else {
        return;
    };
    if held.is_none() {
        *held = file();
    }
    if let Some(file) = held.as_mut() {
        let _ = file.write_all(text.as_bytes());
    }
}
