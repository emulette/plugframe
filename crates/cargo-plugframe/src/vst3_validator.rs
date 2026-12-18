//! Steinberg's VST3 validator, built from the VST3 SDK (MIT) at a fixed commit into `vst3sdk/<commit>` in the target
//! folder the first time it is needed, then run on the bundle.

use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::command;
use crate::errors;
use crate::package::Package;

const SDK_REPOSITORY: &str = "https://github.com/steinbergmedia/vst3sdk.git";
/// v3.8.0_build_66.
const SDK_COMMIT: &str = "9fad9770f2ae8542ab1a548a68c1ad1ac690abe0";
/// The SDK's parts the validator is built from.
const SDK_PARTS: [&str; 4] = ["base", "pluginterfaces", "public.sdk", "cmake"];
/// The CMake generator the validator is built with: Xcode, Visual Studio for x64, or Makefiles.
#[cfg(target_os = "macos")]
const GENERATOR: [&str; 2] = ["-G", "Xcode"];
#[cfg(windows)]
const GENERATOR: [&str; 2] = ["-A", "x64"];
#[cfg(target_os = "linux")]
const GENERATOR: [&str; 2] = ["-G", "Unix Makefiles"];

/// The macOS the validator is built for: 12.0, which Xcode builds for from Xcode 14 on. The SDK's own default, 10.13,
/// is older than recent Xcode builds for.
#[cfg(target_os = "macos")]
const PLATFORM: &[&str] = &["-DCMAKE_OSX_DEPLOYMENT_TARGET=12.0"];
#[cfg(windows)]
const PLATFORM: &[&str] = &[];
/// The configuration Makefiles build, which they take when CMake generates them, not as they build; the SDK puts the
/// validator in the folder of its name.
#[cfg(target_os = "linux")]
const PLATFORM: &[&str] = &["-DCMAKE_BUILD_TYPE=Release"];

/// Runs the validator on `bundle`; an error unless every test passes.
pub(crate) fn validate(package: &Package, bundle: &Path) -> Result<(), String> {
    if !bundle.exists() {
        return Err(errors::BUNDLE_NOT_BUILT.to_owned());
    }
    let validator = build(package)?;
    command::run(
        Command::new(validator).arg(bundle),
        errors::VST3_VALIDATOR_FAILED,
    )
}

/// The validator, built if it is not yet.
fn build(package: &Package) -> Result<PathBuf, String> {
    let sdk = package.target_directory.join("vst3sdk").join(SDK_COMMIT);
    let validator = sdk
        .join("build/bin/Release")
        .join(format!("validator{EXE_SUFFIX}"));
    if validator.exists() {
        return Ok(validator);
    }
    let source = sdk.join("src");
    if !checked_out(&source) {
        // A checkout stopped part-way, as by a failed fetch, starts over.
        if source.exists() {
            fs::remove_dir_all(&source)
                .map_err(|error| format!("{}: {error}", errors::VST3_SDK_NOT_REMOVED))?;
        }
        command::run(
            Command::new("git").args(["init", "--quiet"]).arg(&source),
            errors::COMMAND_FAILED,
        )?;
        // The SDK's submodules are named relative to its own remote, so the remote is the repository's origin.
        for arguments in [
            &["remote", "add", "origin", SDK_REPOSITORY][..],
            &["fetch", "--quiet", "--depth", "1", "origin", SDK_COMMIT],
            &["checkout", "--quiet", "FETCH_HEAD"],
        ] {
            command::run(
                Command::new("git").current_dir(&source).args(arguments),
                errors::COMMAND_FAILED,
            )?;
        }
        command::run(
            Command::new("git")
                .current_dir(&source)
                .args(["submodule", "update", "--init", "--depth", "1"])
                .args(SDK_PARTS),
            errors::COMMAND_FAILED,
        )?;
    }
    command::run(
        Command::new("cmake")
            .arg("-S")
            .arg(&source)
            .arg("-B")
            .arg(sdk.join("build"))
            .args(GENERATOR)
            .args(PLATFORM)
            .args([
                "-DSMTG_ENABLE_VSTGUI_SUPPORT=OFF",
                "-DSMTG_ENABLE_VST3_PLUGIN_EXAMPLES=OFF",
                "-DSMTG_ENABLE_VST3_HOSTING_EXAMPLES=OFF",
            ]),
        errors::COMMAND_FAILED,
    )?;
    command::run(
        Command::new("cmake")
            .arg("--build")
            .arg(sdk.join("build"))
            .args(["--config", "Release", "--target", "validator"]),
        errors::COMMAND_FAILED,
    )?;
    Ok(validator)
}

/// Whether the SDK's checkout in `source` finished: each part the validator is built from holds its files, which
/// only the last step, the submodules' update, puts there.
fn checked_out(source: &Path) -> bool {
    SDK_PARTS.iter().all(|part| {
        fs::read_dir(source.join(part)).is_ok_and(|mut entries| entries.next().is_some())
    })
}
