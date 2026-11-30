//! Cargo, run from the workspace root.

use std::env;
use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::errors;
use crate::package::Package;

/// The cargo that ran cargo-plugframe, or the one on the path.
pub(crate) fn program() -> OsString {
    env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// How cargo builds the library, as the command line asks.
#[derive(Default)]
pub(crate) struct Build {
    /// With the release profile.
    pub(crate) release: bool,
    /// The package's features to build with, as `--features` takes them.
    pub(crate) features: Option<String>,
    /// With the lockfile as it is, as `--locked` asks.
    pub(crate) locked: bool,
}

/// Builds the package's library as `build` says; returns the path of its dynamic library.
pub(crate) fn build_library(package: &Package, build: &Build) -> Result<PathBuf, String> {
    built(
        package,
        build,
        &format!("{DLL_PREFIX}{}{DLL_SUFFIX}", package.library),
    )
}

/// Builds the package's library as `build` says; returns the path of its static library, which the C++ glue links.
pub(crate) fn build_static_library(package: &Package, build: &Build) -> Result<PathBuf, String> {
    #[cfg(target_os = "macos")]
    let name = format!("lib{}.a", package.library);
    #[cfg(windows)]
    let name = format!("{}.lib", package.library);
    built(package, build, &name)
}

/// Builds the package's library; returns the file named `name` cargo says it built of it, wherever the build's target
/// and profile put it. Cargo's diagnostics go to the terminal as they come.
fn built(package: &Package, build: &Build, name: &str) -> Result<PathBuf, String> {
    let mut command = Command::new(program());
    command
        .args([
            "build",
            "--package",
            &package.name,
            "--lib",
            "--message-format=json-render-diagnostics",
        ])
        .current_dir(&package.workspace_root)
        .stderr(Stdio::inherit());
    if build.release {
        command.arg("--release");
    }
    if let Some(features) = &build.features {
        command.args(["--features", features]);
    }
    if build.locked {
        command.arg("--locked");
    }
    let output = command
        .output()
        .map_err(|error| format!("{}: {error}", errors::CARGO_FAILED))?;
    if !output.status.success() {
        return Err(format!("{}: {}", errors::CARGO_FAILED, output.status));
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| {
            message["reason"] == "compiler-artifact"
                && message["target"]["name"] == package.library.as_str()
        })
        .filter_map(|message| message["filenames"].as_array().cloned())
        .flatten()
        .filter_map(|file| file.as_str().map(PathBuf::from))
        .find(|file| file.file_name().is_some_and(|file_name| file_name == name))
        .ok_or_else(|| format!("{}: {name}", errors::LIBRARY_NOT_BUILT))
}
