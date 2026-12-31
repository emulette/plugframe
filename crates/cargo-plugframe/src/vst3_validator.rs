//! Steinberg's VST3 validator, built from the VST3 SDK (MIT) at a fixed commit into `vst3sdk/<commit>` in the target
//! folder the first time it is needed, then run on the bundle.

use std::env::consts::EXE_SUFFIX;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::command;
use crate::errors::ValidationError;
use crate::fetched;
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
pub(crate) fn validate(package: &Package, bundle: &Path) -> Result<(), ValidationError> {
    let validator = build(package)?;
    command::run(Command::new(validator).arg(bundle)).map_err(ValidationError::Vst3Validator)
}

/// The validator, built if it is not yet.
fn build(package: &Package) -> Result<PathBuf, ValidationError> {
    let sdk = package.target_directory.join("vst3sdk").join(SDK_COMMIT);
    let validator = sdk
        .join("build/bin/Release")
        .join(format!("validator{EXE_SUFFIX}"));
    if validator.exists() {
        return Ok(validator);
    }
    let source = sdk.join("src");
    fetched::once(
        &source,
        "CMakeLists.txt",
        ValidationError::CheckoutNotMade,
        || check_out(&source),
    )?;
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
    )
    .map_err(ValidationError::ValidatorNotBuilt)?;
    let mut build = Command::new("cmake");
    build.arg("--build").arg(sdk.join("build")).args([
        "--config",
        "Release",
        "--target",
        "validator",
    ]);
    // Make runs one job without a number, and as many as there are files with `--parallel` alone.
    #[cfg(target_os = "linux")]
    build.arg("--parallel").arg(
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .to_string(),
    );
    command::run(&mut build).map_err(ValidationError::ValidatorNotBuilt)?;
    Ok(validator)
}

/// Checks the SDK out in `source`, with the parts the validator is built from.
fn check_out(source: &Path) -> Result<(), ValidationError> {
    command::run(Command::new("git").args(["init", "--quiet"]).arg(source))
        .map_err(ValidationError::ValidatorNotBuilt)?;
    // The SDK's submodules are named relative to its own remote, so the remote is the repository's origin.
    for arguments in [
        &["remote", "add", "origin", SDK_REPOSITORY][..],
        &["fetch", "--quiet", "--depth", "1", "origin", SDK_COMMIT],
        &["checkout", "--quiet", "FETCH_HEAD"],
    ] {
        command::run(Command::new("git").current_dir(source).args(arguments))
            .map_err(ValidationError::ValidatorNotBuilt)?;
    }
    command::run(
        Command::new("git")
            .current_dir(source)
            .args(["submodule", "update", "--init", "--depth", "1"])
            .args(SDK_PARTS),
    )
    .map_err(ValidationError::ValidatorNotBuilt)
}
