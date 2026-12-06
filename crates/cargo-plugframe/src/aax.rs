//! The AAX bundle: the package's library built as a static library, then linked by CMake with plugframe-glue's C++ AAX
//! glue against the developer's Avid AAX SDK, into `target/bundles/<name>.aaxplugin`, for the machine it is built on:
//! arm64 on macOS, x64 on Windows. The SDK is not part of plugframe: its folder is `--aax-sdk`, or `AAX_SDK_DIR`. The
//! bundle carries the SDK's notice, which Avid's license asks every copy of its code to keep.
//!
//! An AAX plugin unsigned by PACE loads only in Pro Tools Developer; signing is the distributor's.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::bundle;
use crate::cargo;
use crate::command;
use crate::errors;
use crate::glue;
use crate::package::{Aax, Package};

const SDK_VARIABLE: &str = "AAX_SDK_DIR";
const NOTICE: &str = "AAX_SDK_NOTICE.txt";
#[cfg(target_os = "macos")]
const ARCHITECTURE: [&str; 1] = ["-DCMAKE_OSX_ARCHITECTURES=arm64"];
#[cfg(windows)]
const ARCHITECTURE: [&str; 2] = ["-A", "x64"];

/// The SDK's name for the category the manifest names.
fn category(name: &str) -> Option<&'static str> {
    Some(match name {
        "effect" => "Effect",
        "eq" => "EQ",
        "dynamics" => "Dynamics",
        "pitch-shift" => "PitchShift",
        "reverb" => "Reverb",
        "delay" => "Delay",
        "modulation" => "Modulation",
        "harmonic" => "Harmonic",
        "noise-reduction" => "NoiseReduction",
        "dither" => "Dither",
        "sound-field" => "SoundField",
        _ => return None,
    })
}

/// `names` as the elements of a C array of string literals, each followed by a comma, its backslashes and quotes
/// escaped.
fn c_strings(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!("\"{}\", ", name.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect()
}

/// An error for AudioSuite plugins the manifest cannot have: a processing one of one width alone, or an analysis one
/// that renders where there is none, or beside a processing one.
fn check_audiosuite(aax: &Aax) -> Result<(), &'static str> {
    if aax.audiosuite_mono.is_some() != aax.audiosuite_stereo.is_some() {
        return Err(errors::AAX_AUDIOSUITE_HALF);
    }
    if aax.analysis_renders && aax.analysis.is_none() {
        return Err(errors::AAX_ANALYSIS_RENDERS_WITHOUT_ANALYSIS);
    }
    if aax.analysis_renders && aax.audiosuite_mono.is_some() {
        return Err(errors::AAX_ANALYSIS_RENDERS_WITH_AUDIOSUITE);
    }
    Ok(())
}

/// Builds the static library and the bundle, against the SDK in `sdk`, or the one `AAX_SDK_DIR` names.
pub(crate) fn build(
    package: &Package,
    build: &cargo::Build,
    sdk: Option<&Path>,
) -> Result<(), String> {
    let aax = package.aax.as_ref().ok_or(errors::AAX_METADATA_MISSING)?;
    let category = category(&aax.category)
        .ok_or_else(|| format!("{}: {:?}", errors::AAX_CATEGORY_UNKNOWN, aax.category))?;
    check_audiosuite(aax)?;
    let sdk = match sdk {
        Some(sdk) => sdk.to_path_buf(),
        None => PathBuf::from(env::var_os(SDK_VARIABLE).ok_or(errors::AAX_SDK_MISSING)?),
    };
    // CMake runs in its build folder: the SDK's path is made absolute first, without the `\\?\` prefix Windows'
    // canonical paths carry, which MSVC cannot open the SDK's sources through.
    let sdk = std::path::absolute(&sdk)
        .ok()
        .filter(|sdk| sdk.join("cmake/AAX_SDKFunctions.cmake").exists())
        .ok_or_else(|| format!("{}: {}", errors::AAX_SDK_MISSING, sdk.display()))?;
    let glue = glue::folder(package, build)?;
    let library = cargo::build_static_library(package, build)?;
    let cmake_build = package
        .target_directory
        .join("aax-build")
        .join(&package.name);
    let bundles = package.target_directory.join("bundles");
    let source = glue.join("cpp/aax");
    glue::clear_stale_build(&cmake_build, &source)?;
    let define = |name: &str, value: &str| format!("-D{name}={value}");
    command::run(
        Command::new("cmake")
            .arg("-S")
            .arg(&source)
            .arg("-B")
            .arg(&cmake_build)
            .arg(define("PF_NAME", &package.bundle_name))
            .arg(define(
                "PF_COPYRIGHT",
                package.copyright.as_deref().unwrap_or(&aax.vendor),
            ))
            .arg(define("PF_VENDOR", &aax.vendor))
            .arg(define("PF_BUNDLE_ID", &package.bundle_id))
            .arg(define("PF_VERSION", &package.version))
            .arg(define("PF_AAX_MANUFACTURER", &aax.manufacturer))
            .arg(define("PF_AAX_PRODUCT", &aax.product))
            .arg(define("PF_AAX_MONO", &aax.mono))
            .arg(define("PF_AAX_STEREO", &aax.stereo))
            .arg(define(
                "PF_AAX_AUDIOSUITE_MONO",
                aax.audiosuite_mono.as_deref().unwrap_or_default(),
            ))
            .arg(define(
                "PF_AAX_AUDIOSUITE_STEREO",
                aax.audiosuite_stereo.as_deref().unwrap_or_default(),
            ))
            .arg(define("PF_AAX_CATEGORY", category))
            .arg(define("PF_EFFECT_ID", &aax.effect_id))
            .arg(define("PF_ANALYSIS_EFFECT_ID", &aax.analysis_effect_id))
            .arg(define("PF_AAX_SHORT_NAMES_C", &c_strings(&aax.short_names)))
            .arg(define(
                "PF_AAX_ANALYSIS",
                aax.analysis.as_deref().unwrap_or_default(),
            ))
            .arg(define(
                "PF_AAX_ANALYSIS_RENDERS",
                if aax.analysis_renders { "1" } else { "0" },
            ))
            .arg(define("PF_RUST_LIBRARY", &library.to_string_lossy()))
            .arg(define("AAX_SDK_DIR", &sdk.to_string_lossy()))
            .arg(define(
                "AAX_SDK_PLUGIN_OUTPUT_DIRECTORY",
                &bundles.to_string_lossy(),
            ))
            .args(ARCHITECTURE)
            .arg(define("CMAKE_BUILD_TYPE", "Release")),
        errors::AAX_NOT_BUILT,
    )?;
    // CMake builds into the bundle a build before left, so the resources are put back from nothing: the page table by
    // the build, which writes it every time, the SDK's notice and the manifest's resources after it, and no file the
    // manifest no longer names.
    let resources = bundles
        .join(format!("{}.aaxplugin", package.bundle_name))
        .join("Contents")
        .join("Resources");
    if resources.exists() {
        fs::remove_dir_all(&resources)
            .map_err(|error| format!("{}: {error}", errors::BUNDLE_NOT_WRITTEN))?;
    }
    command::run(
        Command::new("cmake")
            .arg("--build")
            .arg(&cmake_build)
            .args(["--config", "Release", "--parallel"]),
        errors::AAX_NOT_BUILT,
    )?;
    let notice = fs::read_to_string(sdk.join("LICENSE.txt"))
        .map_err(|error| format!("{}: {error}", errors::AAX_NOTICE_NOT_COPIED))?;
    fs::create_dir_all(&resources)
        .and_then(|()| fs::write(resources.join(NOTICE), notice))
        .map_err(|error| format!("{}: {error}", errors::AAX_NOTICE_NOT_COPIED))?;
    bundle::copy_resources(package, &resources)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aax(audiosuite: bool, analysis: bool, analysis_renders: bool) -> Aax {
        let code = |present: bool, code: &str| present.then(|| code.to_owned());
        Aax {
            manufacturer: "Pfrm".to_owned(),
            product: "PfTs".to_owned(),
            mono: "PfT1".to_owned(),
            stereo: "PfT2".to_owned(),
            audiosuite_mono: code(audiosuite, "PfT3"),
            audiosuite_stereo: code(audiosuite, "PfT4"),
            analysis: code(analysis, "PfT5"),
            analysis_renders,
            vendor: "plugframe".to_owned(),
            category: "effect".to_owned(),
            effect_id: "dev.plugframe.test".to_owned(),
            analysis_effect_id: "dev.plugframe.test.analysis".to_owned(),
            short_names: Vec::new(),
        }
    }

    #[test]
    fn an_analysis_that_renders_is_the_one_audiosuite_plugin() {
        assert_eq!(check_audiosuite(&aax(false, true, true)), Ok(()));
        assert_eq!(check_audiosuite(&aax(true, true, false)), Ok(()));
        assert_eq!(
            check_audiosuite(&aax(false, false, true)),
            Err(errors::AAX_ANALYSIS_RENDERS_WITHOUT_ANALYSIS)
        );
        assert_eq!(
            check_audiosuite(&aax(true, true, true)),
            Err(errors::AAX_ANALYSIS_RENDERS_WITH_AUDIOSUITE)
        );
    }
}
