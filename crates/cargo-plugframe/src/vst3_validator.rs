//! Steinberg's VST3 validator, built from the VST3 SDK (MIT) at a fixed commit, fetched by its tag, into `vst3sdk` in
//! the target folder the first time it is needed, then run on the bundle.

use std::env::consts::EXE_SUFFIX;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::command;
use crate::errors;
use crate::package::Package;

const SDK_REPOSITORY: &str = "https://github.com/steinbergmedia/vst3sdk.git";
const SDK_TAG: &str = "v3.8.0_build_66";
/// The commit `SDK_TAG` names: a tag can be moved, a commit cannot.
const SDK_COMMIT: &str = "9fad9770f2ae8542ab1a548a68c1ad1ac690abe0";
/// The SDK's parts the validator is built from.
const SDK_PARTS: [&str; 4] = ["base", "pluginterfaces", "public.sdk", "cmake"];
/// The CMake generator the validator is built with: Xcode, or Visual Studio for x64.
#[cfg(target_os = "macos")]
const GENERATOR: [&str; 2] = ["-G", "Xcode"];
#[cfg(windows)]
const GENERATOR: [&str; 2] = ["-A", "x64"];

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
    let sdk = package.target_directory.join("vst3sdk");
    let validator = sdk
        .join("build/bin/Release")
        .join(format!("validator{EXE_SUFFIX}"));
    if validator.exists() {
        return Ok(validator);
    }
    let source = sdk.join("src");
    if !source.exists() {
        command::run(
            Command::new("git")
                .args([
                    "clone",
                    "--quiet",
                    "--depth",
                    "1",
                    "--branch",
                    SDK_TAG,
                    SDK_REPOSITORY,
                ])
                .arg(&source),
            errors::COMMAND_FAILED,
        )?;
        let head = Command::new("git")
            .current_dir(&source)
            .args(["rev-parse", "HEAD"])
            .output()
            .map_err(|error| format!("{}: {error}", errors::COMMAND_FAILED))?;
        if String::from_utf8_lossy(&head.stdout).trim() != SDK_COMMIT {
            return Err(errors::SDK_COMMIT_DIFFERS.to_owned());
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
