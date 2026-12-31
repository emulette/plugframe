//! The CLAP community's clap-validator (MIT), built from its repository at a fixed commit into
//! `clap-validator/<commit>` in the target folder the first time it is needed, then run on the CLAP bundle.
//!
//! The commit is the first after release 0.4.1 whose `param-set-events` tests send parameter changes that change the
//! values: 0.4.1 sends values from a fixed seed, which can leave a parameter as it was and fail a plugin that takes
//! the changes.

use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cargo;
use crate::command;
use crate::errors::ValidationError;
use crate::fetched;
use crate::package::Package;

const REPOSITORY: &str = "https://github.com/free-audio/clap-validator.git";
/// Fetched by its hash, which names its contents, unlike a tag or a branch.
const COMMIT: &str = "e11b52b57d44f6304108fd0bfa269ea4a804d7c2";

/// Runs the validator on `bundle`; an error unless every test passes or is skipped.
pub(crate) fn validate(package: &Package, bundle: &Path) -> Result<(), ValidationError> {
    let validator = build(package)?;
    command::run(Command::new(validator).arg("validate").arg(bundle))
        .map_err(ValidationError::ClapValidator)
}

/// The validator, built if it is not yet.
fn build(package: &Package) -> Result<PathBuf, ValidationError> {
    let folder = package.target_directory.join("clap-validator").join(COMMIT);
    let target = folder.join("build");
    let validator = target.join("release").join(executable());
    if validator.exists() {
        return Ok(validator);
    }
    let source = folder.join("src");
    fetched::once(
        &source,
        "Cargo.toml",
        ValidationError::CheckoutNotMade,
        || check_out(&source),
    )?;
    compile(&source, &target, &validator)?;
    Ok(validator)
}

fn executable() -> String {
    format!("clap-validator{EXE_SUFFIX}")
}

/// Checks the validator's sources out in `source`.
fn check_out(source: &Path) -> Result<(), ValidationError> {
    command::run(Command::new("git").args(["init", "--quiet"]).arg(source))
        .map_err(ValidationError::ValidatorNotBuilt)?;
    for arguments in [
        &["fetch", "--quiet", "--depth", "1", REPOSITORY, COMMIT][..],
        &["checkout", "--quiet", "FETCH_HEAD"],
    ] {
        command::run(Command::new("git").current_dir(source).args(arguments))
            .map_err(ValidationError::ValidatorNotBuilt)?;
    }
    Ok(())
}

/// Builds the validator of `source` in the folder `target` and puts it at `validator`. It runs on this machine, so it is
/// built for this machine by name and without flags of rustc's, whatever target and flags the environment or a cargo
/// configuration sets: the plugin may be built for another, and with flags the validator does not build with, as a
/// sanitizer's.
fn compile(source: &Path, target: &Path, validator: &Path) -> Result<(), ValidationError> {
    let host = cargo::host(source).map_err(ValidationError::ValidatorNotBuilt)?;
    command::run(
        Command::new(cargo::program())
            .args([
                "build",
                "--release",
                "--locked",
                "--package",
                "clap-validator",
                "--target",
                &host,
            ])
            .arg("--manifest-path")
            .arg(source.join("Cargo.toml"))
            .arg("--target-dir")
            .arg(target)
            // Cargo reads it first, and no other flags where it is set, though empty.
            .env("CARGO_ENCODED_RUSTFLAGS", "")
            .current_dir(source),
    )
    .map_err(ValidationError::ValidatorNotBuilt)?;
    validator
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| {
            let built = target.join(&host).join("release").join(executable());
            fs::rename(built, validator)
        })
        .map_err(|error| ValidationError::ValidatorNotBuilt(error.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_validator_is_built_for_this_machine_where_cargo_is_configured_for_another() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let source = folder.path().join("src");
        let write = |file: &str, text: &str| {
            let file = source.join(file);
            file.parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| fs::write(&file, text))
                .expect("the test's temporary folder can be written");
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"clap-validator\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
        );
        write(
            "Cargo.lock",
            "version = 3\n\n[[package]]\nname = \"clap-validator\"\nversion = \"0.1.0\"\n",
        );
        write(
            "src/main.rs",
            "#![allow(unexpected_cfgs)]\n\n#[cfg(plugin_flag)]\ncompile_error!(\"built with the plugin's flags\");\n\nfn main() {}\n",
        );
        // As `CARGO_BUILD_TARGET` and `RUSTFLAGS` do, it has cargo build for that target, into a folder of its name, and
        // with those flags.
        write(
            ".cargo/config.toml",
            "[build]\ntarget = \"wasm32-unknown-unknown\"\nrustflags = [\"--cfg\", \"plugin_flag\"]\n",
        );
        let target = folder.path().join("build");
        let validator = target.join("release").join(executable());
        compile(&source, &target, &validator).expect("the validator builds");
        assert!(validator.exists());
    }
}
