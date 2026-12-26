//! `cargo plugframe validate-aax`: runs the program the developer names on the AAX bundle.
//!
//! Avid gives its validator to its developers, and plugframe has nothing of it: the program is the developer's own
//! command around it, which takes the bundle's path as its one argument and fails where the plugin does not pass.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::aax;
use crate::command;
use crate::errors::{AaxError, Error, ManifestError};
use crate::hot_reload;
use crate::package::Package;

/// Runs `given`, the program of `--aax-validator`, or `named`, what the environment names, on the package's bundle; an
/// error unless it succeeds.
pub(crate) fn validate(
    package: &Package,
    given: Option<&Path>,
    named: Option<OsString>,
) -> Result<(), Error> {
    if package.aax.is_none() {
        return Err(ManifestError::NoAax.into());
    }
    let program = given
        .map(Path::as_os_str)
        .or(named.as_deref())
        .filter(|program| !program.is_empty())
        .ok_or(AaxError::NoValidator)?;
    let bundle = aax::path(package);
    if !bundle.exists() {
        return Err(AaxError::NotBuilt.into());
    }
    hot_reload::refuse_shell(&binary(package, &bundle))?;
    run(program, &bundle).map_err(Error::from)
}

fn run(program: &OsStr, bundle: &Path) -> Result<(), AaxError> {
    command::run(Command::new(program).arg(bundle)).map_err(AaxError::Validator)
}

/// The binary of the package's AAX bundle `bundle`.
fn binary(package: &Package, bundle: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    return crate::bundle::binary(package, bundle);
    #[cfg(windows)]
    bundle
        .join("Contents")
        .join("x64")
        .join(format!("{}.aaxplugin", package.bundle_name))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::errors::ValidationError;
    use crate::package::tests::{aax, package};

    const WRITABLE: &str = "the test's temporary folder can be written";

    /// A program in `folder` that succeeds where its one argument is a folder, and `fails` is not asked for.
    fn program(folder: &Path, fails: bool) -> PathBuf {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let program = folder.join(if fails { "fails" } else { "passes" });
            let test = if fails {
                "exit 1"
            } else {
                "[ $# -eq 1 ] && [ -d \"$1\" ]"
            };
            fs::write(&program, format!("#!/bin/sh\n{test}\n")).expect(WRITABLE);
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect(WRITABLE);
            program
        }
        #[cfg(windows)]
        {
            let program = folder.join(if fails { "fails.cmd" } else { "passes.cmd" });
            let test = if fails {
                "exit /b 1"
            } else {
                "if exist \"%~1\\\" if \"%~2\"==\"\" exit /b 0\r\nexit /b 1"
            };
            fs::write(&program, format!("@echo off\r\n{test}\r\n")).expect(WRITABLE);
            program
        }
    }

    #[test]
    fn the_program_named_decides_whether_the_bundle_passes() {
        let folder = tempfile::tempdir().expect(WRITABLE);
        let (passes, fails) = (program(folder.path(), false), program(folder.path(), true));
        let mut package = package(None, None);
        package.target_directory = folder.path().join("target");
        let run = |package: &Package, given: Option<&Path>, named: Option<&Path>| {
            validate(package, given, named.map(OsString::from))
        };
        assert!(matches!(
            run(&package, Some(&passes), None),
            Err(Error::Manifest(ManifestError::NoAax))
        ));
        package.aax = Some(aax(&[], None));
        assert!(matches!(
            run(&package, Some(&passes), None),
            Err(Error::Aax(AaxError::NotBuilt))
        ));

        let binary = binary(&package, &aax::path(&package));
        fs::create_dir_all(binary.parent().expect("the binary is in the bundle")).expect(WRITABLE);
        fs::write(&binary, "a plugin").expect(WRITABLE);
        assert!(run(&package, Some(&passes), None).is_ok());
        assert!(run(&package, None, Some(&passes)).is_ok());
        assert!(run(&package, Some(&passes), Some(&fails)).is_ok());
        assert!(matches!(
            run(&package, None, Some(&fails)),
            Err(Error::Aax(AaxError::Validator(_)))
        ));
        for named in [None, Some(Path::new(""))] {
            assert!(matches!(
                run(&package, None, named),
                Err(Error::Aax(AaxError::NoValidator))
            ));
        }

        fs::write(&binary, hot_reload::MARKER).expect(WRITABLE);
        assert!(matches!(
            run(&package, Some(&passes), None),
            Err(Error::Validation(ValidationError::HotReloadShell(_)))
        ));
    }
}
