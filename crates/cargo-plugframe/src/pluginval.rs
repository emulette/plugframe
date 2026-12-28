//! Tracktion's pluginval (GPL-3.0), which loads a plugin in a JUCE host and tests it as hosts use it: opening it cold
//! and warm, processing at several sample rates and block sizes, its editor while it processes, its state, automation
//! from other threads, its buses, and parameters fuzzed. It is run, not linked or shipped: release 1.0.4 is downloaded
//! into `pluginval/1.0.4` in the target folder the first time it is needed, its archive checked against the SHA-256 it
//! had when plugframe took it, then run at strictness 10 on a VST3 bundle and on an installed AU. The release does not
//! load CLAP plugins.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::command;
use crate::errors::ValidationError;
use crate::fetched;
use crate::package::Package;

const VERSION: &str = "1.0.4";
const STRICTNESS: &str = "10";
#[cfg(target_os = "macos")]
const ARCHIVE: &str = "pluginval_macOS.zip";
#[cfg(target_os = "macos")]
const ARCHIVE_SHA256: &str = "3c4c533bda0c5059eea3ddaea752d757ee2025041f0f47e6bcb0e87f6082b29f";
#[cfg(target_os = "macos")]
const EXECUTABLE: &str = "pluginval.app/Contents/MacOS/pluginval";
#[cfg(windows)]
const ARCHIVE: &str = "pluginval_Windows.zip";
#[cfg(windows)]
const ARCHIVE_SHA256: &str = "c08e61ce3b96db41636f8ec7e76f4c7e2c13ebdac7fa1b5a1f52b4f32ec715ab";
#[cfg(windows)]
const EXECUTABLE: &str = "pluginval.exe";
#[cfg(target_os = "linux")]
const ARCHIVE: &str = "pluginval_Linux.zip";
#[cfg(target_os = "linux")]
const ARCHIVE_SHA256: &str = "c01c49d8063965c4c2dea8324468336768f5c9139e0b1caebde14c2400b55352";
#[cfg(target_os = "linux")]
const EXECUTABLE: &str = "pluginval";

/// Runs pluginval on the plugin at `plugin`; an error unless every test passes.
pub(crate) fn validate(package: &Package, plugin: &Path) -> Result<(), ValidationError> {
    let mut pluginval = Command::new(fetch(package)?);
    // macOS's App Nap throttles pluginval while none of its windows is in front, as in CI or behind a terminal, and its
    // editor tests then take several times as long. These arguments turn App Nap off for this process alone.
    #[cfg(target_os = "macos")]
    pluginval.args(["-NSAppSleepDisabled", "YES"]);
    command::run(
        pluginval
            .args(["--strictness-level", STRICTNESS, "--validate"])
            .arg(plugin),
    )
    .map_err(ValidationError::Pluginval)
}

/// pluginval, downloaded and checked if it is not yet.
fn fetch(package: &Package) -> Result<PathBuf, ValidationError> {
    let folder = package.target_directory.join("pluginval").join(VERSION);
    fetched::once(
        &folder,
        EXECUTABLE,
        |error| ValidationError::PluginvalNotFetched(error.into()),
        || download(&folder),
    )?;
    Ok(folder.join(EXECUTABLE))
}

/// Downloads pluginval's archive, checks it and unpacks it into `folder`.
fn download(folder: &Path) -> Result<(), ValidationError> {
    let written = |result: std::io::Result<()>| {
        result.map_err(|error| ValidationError::PluginvalNotFetched(error.into()))
    };
    written(fs::create_dir_all(folder))?;
    let archive = folder.join(ARCHIVE);
    command::run(
        Command::new("curl")
            .args([
                "--silent",
                "--show-error",
                "--fail",
                "--location",
                "--output",
            ])
            .arg(&archive)
            .arg(format!(
                "https://github.com/Tracktion/pluginval/releases/download/v{VERSION}/{ARCHIVE}"
            )),
    )
    .map_err(ValidationError::PluginvalNotFetched)?;
    let bytes =
        fs::read(&archive).map_err(|error| ValidationError::PluginvalNotFetched(error.into()))?;
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if digest != ARCHIVE_SHA256 {
        written(fs::remove_file(&archive))?;
        return Err(ValidationError::PluginvalChanged(digest));
    }
    command::run(&mut unzip(&archive, folder)).map_err(ValidationError::PluginvalNotFetched)?;
    written(fs::remove_file(&archive))
}

/// The command that unpacks the zip `archive` into `folder`, keeping the app's bundle as it is signed.
#[cfg(target_os = "macos")]
fn unzip(archive: &Path, folder: &Path) -> Command {
    let mut command = Command::new("ditto");
    command.args(["-x", "-k"]).arg(archive).arg(folder);
    command
}

#[cfg(windows)]
fn unzip(archive: &Path, folder: &Path) -> Command {
    let mut command = Command::new("tar");
    command.arg("-xf").arg(archive).arg("-C").arg(folder);
    command
}

/// The zip keeps the executable's mode, which `unzip` restores.
#[cfg(target_os = "linux")]
fn unzip(archive: &Path, folder: &Path) -> Command {
    let mut command = Command::new("unzip");
    command.arg("-q").arg(archive).arg("-d").arg(folder);
    command
}
