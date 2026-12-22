//! The CLAP community's clap-validator (MIT), built from its repository at a fixed commit into
//! `clap-validator/<commit>` in the target folder the first time it is needed, then run on the CLAP bundle.
//!
//! The commit is the first after release 0.4.1 whose `param-set-events` tests send parameter changes that change the
//! values: 0.4.1 sends values from a fixed seed, which can leave a parameter as it was and fail a plugin that takes
//! the changes.

use std::env::consts::EXE_SUFFIX;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cargo;
use crate::command;
use crate::errors;
use crate::package::Package;

const REPOSITORY: &str = "https://github.com/free-audio/clap-validator.git";
/// Fetched by its hash, which names its contents, unlike a tag or a branch.
const COMMIT: &str = "e11b52b57d44f6304108fd0bfa269ea4a804d7c2";

/// Runs the validator on `bundle`; an error unless every test passes or is skipped.
pub(crate) fn validate(package: &Package, bundle: &Path) -> Result<(), String> {
    if !bundle.exists() {
        return Err(errors::BUNDLE_NOT_BUILT.to_owned());
    }
    let validator = build(package)?;
    command::run(
        Command::new(validator).arg("validate").arg(bundle),
        "the CLAP bundle failed clap-validator",
    )
}

/// The validator, built if it is not yet.
fn build(package: &Package) -> Result<PathBuf, String> {
    let folder = package.target_directory.join("clap-validator").join(COMMIT);
    let target = folder.join("build");
    let validator = target
        .join("release")
        .join(format!("clap-validator{EXE_SUFFIX}"));
    if validator.exists() {
        return Ok(validator);
    }
    let source = folder.join("src");
    if !source.join("Cargo.toml").exists() {
        command::run(
            Command::new("git").args(["init", "--quiet"]).arg(&source),
            errors::COMMAND_FAILED,
        )?;
        command::run(
            Command::new("git")
                .current_dir(&source)
                .args(["fetch", "--quiet", "--depth", "1", REPOSITORY, COMMIT]),
            errors::COMMAND_FAILED,
        )?;
        command::run(
            Command::new("git")
                .current_dir(&source)
                .args(["checkout", "--quiet", "FETCH_HEAD"]),
            errors::COMMAND_FAILED,
        )?;
    }
    command::run(
        Command::new(cargo::program())
            .args([
                "build",
                "--release",
                "--locked",
                "--package",
                "clap-validator",
            ])
            .arg("--manifest-path")
            .arg(source.join("Cargo.toml"))
            .arg("--target-dir")
            .arg(&target)
            .current_dir(&source),
        errors::COMMAND_FAILED,
    )?;
    Ok(validator)
}
