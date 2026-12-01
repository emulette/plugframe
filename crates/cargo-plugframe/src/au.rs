//! The AU bundle: the package's library built as a static library, then linked by CMake with plugframe-glue's C++ AU
//! glue and the AudioUnitSDK it carries, into `target/bundles/<name>.component`, signed ad hoc. Arm64 only, as the
//! other bundles are.
//!
//! `auval` finds an AU in the system's registry, not by path, so validating installs the bundle where the user's AUs
//! are, in `~/Library/Audio/Plug-Ins/Components`, where the registry sees it change, and removes it once auval is done,
//! so that hosts do not find a build left there. A bundle of the same name installed there already, as a release of the
//! plugin is, is left alone: validating stops and says so, rather than replace it and then remove it. So does any bundle
//! in the user's or the system's AU folder that declares the unit's codes: the registry may give auval and pluginval
//! that one instead, which they would check in this build's place.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde_json::Value;

use crate::bundle;
use crate::cargo;
use crate::command;
use crate::errors;
use crate::glue;
use crate::package::{Au, Package};
use crate::pluginval;

const ARCHITECTURES: &str = "arm64";
/// What auval says of a unit the registry does not have.
const NOT_REGISTERED: &str = "didn't find the component";
/// How many times auval runs while the registry has not yet seen the bundle, and how long apart.
const REGISTRY_ATTEMPTS: u32 = 10;
const REGISTRY_WAIT: Duration = Duration::from_secs(1);
/// The user's AU folder, under the home folder, and the system's.
const USER_COMPONENTS: &str = "Library/Audio/Plug-Ins/Components";
const SYSTEM_COMPONENTS: &str = "/Library/Audio/Plug-Ins/Components";
/// The type of an effect unit.
const EFFECT_TYPE: &str = "aufx";

fn au(package: &Package) -> Result<&Au, String> {
    package
        .au
        .as_ref()
        .ok_or_else(|| errors::AU_METADATA_MISSING.to_owned())
}

/// Builds the static library and the bundle, and signs it.
pub(crate) fn build(package: &Package, build: &cargo::Build) -> Result<(), String> {
    let au = au(package)?;
    let glue = glue::folder(package)?;
    let library = cargo::build_static_library(package, build)?;
    let cmake_build = package
        .target_directory
        .join("au-build")
        .join(&package.name);
    let bundles = package.target_directory.join("bundles");
    let bundle = path(package);
    if bundle.exists() {
        fs::remove_dir_all(&bundle)
            .map_err(|error| format!("{}: {error}", errors::BUNDLE_NOT_WRITTEN))?;
    }
    let source = glue.join("cpp/au");
    glue::clear_stale_build(&cmake_build, &source)?;
    let define = |name: &str, value: &str| format!("-D{name}={value}");
    command::run(
        Command::new("cmake")
            .arg("-S")
            .arg(&source)
            .arg("-B")
            .arg(&cmake_build)
            .arg(define("PF_NAME", &package.bundle_name))
            .arg(define("PF_VENDOR", &au.vendor))
            .arg(define("PF_DESCRIPTION", &au.description))
            .arg(define(
                "PF_COPYRIGHT",
                package.copyright.as_deref().unwrap_or_default(),
            ))
            .arg(define("PF_BUNDLE_ID", &package.bundle_id))
            .arg(define("PF_VERSION", &package.version))
            .arg(define("PF_SUBTYPE", &au.subtype))
            .arg(define("PF_MANUFACTURER", &au.manufacturer))
            .arg(define("PF_RUST_LIBRARY", &library.to_string_lossy()))
            .arg(define("PF_BUNDLE_DIRECTORY", &bundles.to_string_lossy()))
            .arg(define("CMAKE_OSX_ARCHITECTURES", ARCHITECTURES))
            .arg(define("CMAKE_BUILD_TYPE", "Release")),
        errors::AU_NOT_BUILT,
    )?;
    command::run(
        Command::new("cmake")
            .arg("--build")
            .arg(&cmake_build)
            .args(["--config", "Release", "--parallel"]),
        errors::AU_NOT_BUILT,
    )?;
    bundle::copy_resources(package, &bundle.join("Contents").join("Resources"))?;
    command::run(
        Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&bundle),
        errors::CODESIGN_FAILED,
    )
}

/// Where the bundle is built.
pub(crate) fn path(package: &Package) -> PathBuf {
    package
        .target_directory
        .join("bundles")
        .join(format!("{}.component", package.bundle_name))
}

/// The codes the registry knows the unit by: its type, subtype and manufacturer.
fn codes(au: &Au) -> [&str; 3] {
    [EFFECT_TYPE, au.subtype.as_str(), au.manufacturer.as_str()]
}

/// Installs the bundle in the user's AU folder, runs `auval` on it and removes it again; an error unless auval passes.
pub(crate) fn validate(package: &Package) -> Result<(), String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or(errors::AU_NOT_INSTALLED)?);
    let folders = [home.join(USER_COMPONENTS), PathBuf::from(SYSTEM_COMPONENTS)];
    let others = declaring(&folders, codes(au(package)?));
    if !others.is_empty() {
        let others: Vec<String> = others
            .iter()
            .map(|other| other.display().to_string())
            .collect();
        return Err(format!(
            "{} ({}): {}",
            errors::AU_CODES_INSTALLED_ALREADY,
            codes(au(package)?).join(" "),
            others.join(", ")
        ));
    }
    let installed = install(package)?;
    // pluginval loads the AU the registry has, which is this one while it is installed.
    let result = run_auval(au(package)?).and_then(|()| pluginval::validate(package, &installed));
    let removed = fs::remove_dir_all(&installed)
        .map_err(|error| format!("{}: {error}", errors::AU_NOT_INSTALLED));
    result.and(removed)
}

/// Installs the bundle in the user's AU folder, where no bundle of its name is; where it is.
fn install(package: &Package) -> Result<PathBuf, String> {
    let bundle = path(package);
    if !bundle.exists() {
        return Err(errors::BUNDLE_NOT_BUILT.to_owned());
    }
    let home = std::env::var_os("HOME").ok_or(errors::AU_NOT_INSTALLED)?;
    let components = PathBuf::from(home).join("Library/Audio/Plug-Ins/Components");
    let installed = components.join(format!("{}.component", package.bundle_name));
    let installing = |result: std::io::Result<()>| {
        result.map_err(|error| format!("{}: {error}", errors::AU_NOT_INSTALLED))
    };
    if installed.exists() {
        return Err(format!(
            "{}: {}",
            errors::AU_INSTALLED_ALREADY,
            installed.display()
        ));
    }
    installing(fs::create_dir_all(&components))?;
    command::run(
        Command::new("ditto").arg(&bundle).arg(&installed),
        errors::AU_NOT_INSTALLED,
    )?;
    Ok(installed)
}

/// The bundles in `folders` whose property list declares a unit of `codes`.
fn declaring(folders: &[PathBuf], codes: [&str; 3]) -> Vec<PathBuf> {
    folders
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|bundle| declares(bundle, codes))
        .collect()
}

/// Whether the property list of `bundle` declares a unit of `codes`; not if it has none that `plutil` reads. Only the
/// units are converted: `plutil` gives no JSON of a list that holds data or dates elsewhere.
fn declares(bundle: &Path, codes: [&str; 3]) -> bool {
    let Ok(output) = Command::new("plutil")
        .args(["-extract", "AudioComponents", "json", "-o", "-"])
        .arg(bundle.join("Contents/Info.plist"))
        .output()
    else {
        return false;
    };
    let Ok(units) = serde_json::from_slice::<Value>(&output.stdout) else {
        return false;
    };
    units.as_array().is_some_and(|units| {
        units.iter().any(|unit| {
            unit["type"] == codes[0]
                && unit["subtype"] == codes[1]
                && unit["manufacturer"] == codes[2]
        })
    })
}

/// Runs `auval` on the unit `au` names once the registry has it, and prints what it says.
fn run_auval(au: &Au) -> Result<(), String> {
    let unit = codes(au);
    // The registry takes a moment to see the bundle installed; until then auval does not find the unit.
    for _ in 1..REGISTRY_ATTEMPTS {
        let output = Command::new("auval")
            .arg("-v")
            .args(unit)
            .output()
            .map_err(|error| format!("{}: {error}", errors::AUVAL_FAILED))?;
        if !String::from_utf8_lossy(&output.stdout).contains(NOT_REGISTERED) {
            std::io::stdout()
                .write_all(&output.stdout)
                .map_err(|error| error.to_string())?;
            return if output.status.success() {
                Ok(())
            } else {
                Err(errors::AUVAL_FAILED.to_owned())
            };
        }
        thread::sleep(REGISTRY_WAIT);
    }
    command::run(
        Command::new("auval").arg("-v").args(unit),
        errors::AUVAL_FAILED,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODES: [&str; 3] = ["aufx", "Prob", "Plgf"];

    /// Writes `name`.component in `folder`, whose property list declares a unit of `codes`.
    fn component(folder: &Path, name: &str, codes: [&str; 3]) -> PathBuf {
        let bundle = folder.join(format!("{name}.component"));
        let contents = bundle.join("Contents");
        fs::create_dir_all(&contents).expect(errors::TEST_FOLDER_WRITTEN);
        let [kind, subtype, manufacturer] = codes;
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>AudioComponents</key>
	<array>
		<dict>
			<key>type</key>
			<string>{kind}</string>
			<key>subtype</key>
			<string>{subtype}</string>
			<key>manufacturer</key>
			<string>{manufacturer}</string>
			<key>version</key>
			<integer>256</integer>
		</dict>
	</array>
</dict>
</plist>
"#
        );
        fs::write(contents.join("Info.plist"), plist).expect(errors::TEST_FOLDER_WRITTEN);
        bundle
    }

    #[test]
    fn a_bundle_declaring_the_codes_is_found_in_either_folder() {
        let user = tempfile::tempdir().expect(errors::TEST_FOLDER_WRITTEN);
        let system = tempfile::tempdir().expect(errors::TEST_FOLDER_WRITTEN);
        let old = component(system.path(), "Old Probe", CODES);
        let folders = [user.path().to_path_buf(), system.path().to_path_buf()];
        assert_eq!(declaring(&folders, CODES), vec![old]);
    }

    #[test]
    fn a_bundle_of_other_codes_is_not() {
        let folder = tempfile::tempdir().expect(errors::TEST_FOLDER_WRITTEN);
        component(folder.path(), "Probe", ["aufx", "Othr", "Plgf"]);
        component(folder.path(), "Other", ["aumu", "Prob", "Plgf"]);
        fs::create_dir_all(folder.path().join("Empty.component"))
            .expect(errors::TEST_FOLDER_WRITTEN);
        assert!(declaring(&[folder.path().to_path_buf()], CODES).is_empty());
    }
}
