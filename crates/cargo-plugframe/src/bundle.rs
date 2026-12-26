//! The VST3 and CLAP bundles, both the one plugin library, which carries either format's entry points.
//!
//! - VST3: on macOS the library as `Contents/MacOS/<name>`, with its `Info.plist` and `PkgInfo`, signed ad hoc; on
//!   Windows as `Contents/x86_64-win/<name>.vst3`; on Linux as `Contents/<architecture>-linux/<name>.so`, the
//!   architecture as `uname -m` names it. `module_info.rs` writes what hosts read of it without loading it.
//! - CLAP: on macOS a bundle laid out as the VST3's; on Windows and Linux the library itself, renamed `<name>.clap`.

use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command;

use serde_json::Value;

#[cfg(target_os = "macos")]
use crate::command;
use crate::describe::{self, What};
use crate::errors::{BuildError, DescriptionError, ManifestError};
use crate::module_info;
use crate::package::Package;

/// A plugin format the library is bundled as.
#[derive(Clone, Copy)]
pub(crate) enum Format {
    Vst3,
    Clap,
}

/// The formats the manifest's `formats` names; both when it names none.
pub(crate) fn formats(package: &Package) -> Result<Vec<Format>, ManifestError> {
    let Some(names) = &package.formats else {
        return Ok(vec![Format::Vst3, Format::Clap]);
    };
    names
        .iter()
        .map(|name| match name.as_str() {
            "vst3" => Ok(Format::Vst3),
            "clap" => Ok(Format::Clap),
            _ => Err(ManifestError::Format(name.clone())),
        })
        .collect()
}

/// Copies the files the manifest's `resources` names into `folder`, a bundle's resources.
pub(crate) fn copy_resources(package: &Package, folder: &Path) -> Result<(), BuildError> {
    for resource in &package.resources {
        let copied = fs::create_dir_all(folder).and_then(|()| {
            let name = resource.file_name().unwrap_or(resource.as_os_str());
            fs::copy(resource, folder.join(name)).map(drop)
        });
        copied.map_err(|error| BuildError::ResourceNotCopied {
            resource: resource.clone(),
            error,
        })?;
    }
    Ok(())
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Format::Vst3 => "vst3",
            Format::Clap => "clap",
        }
    }
}

/// Where the bundle of `format` is built.
pub(crate) fn path(package: &Package, format: Format) -> PathBuf {
    package.target_directory.join("bundles").join(format!(
        "{}.{}",
        package.bundle_name,
        format.extension()
    ))
}

/// What the VST3 plugin in `library`, as cargo built it, says of itself for the bundle's module info; `None`, said in a
/// note, where it does not: hosts then load the plugin and ask it.
///
/// # Errors
///
/// An error for a library without a VST3 factory, which no host would load.
pub(crate) fn module(library: &Path) -> Result<Option<Value>, DescriptionError> {
    match describe::vst3(library, What::Module) {
        Ok(module) => Ok(Some(module)),
        Err(error @ DescriptionError::NoFactory(_)) => Err(error),
        Err(error) => {
            crate::note(&format!(
                "the VST3 bundle has no moduleinfo.json, and hosts load the plugin to know it: {error}"
            ));
            Ok(None)
        }
    }
}

/// Wraps `library` as the package's bundle of `format`, replacing the one built before; a VST3 bundle with the module
/// info of `module`, what the plugin says of itself, where it is given.
pub(crate) fn write(
    package: &Package,
    format: Format,
    library: &Path,
    module: Option<&Value>,
) -> Result<(), BuildError> {
    let bundle = path(package, format);
    let written = |result: std::io::Result<()>| {
        result.map_err(|error| BuildError::BundleNotWritten {
            bundle: bundle.clone(),
            error,
        })
    };
    if bundle.is_dir() {
        written(fs::remove_dir_all(&bundle))?;
    } else if bundle.exists() {
        written(fs::remove_file(&bundle))?;
    }
    written(lay_out(package, format, &bundle, library))?;
    #[cfg(target_os = "macos")]
    name_library(&binary(package, &bundle), &package.bundle_name)?;
    if let Some(resources) = resources(format, &bundle) {
        fill_resources(package, format, &resources, module)?;
    }
    sign(&bundle)
}

/// Fills `folder`, the resources of the package's bundle of `format`: the manifest's, and the module info of `module`
/// in a VST3 bundle, where it is given.
fn fill_resources(
    package: &Package,
    format: Format,
    folder: &Path,
    module: Option<&Value>,
) -> Result<(), BuildError> {
    copy_resources(package, folder)?;
    match (format, module) {
        (Format::Vst3, Some(module)) => module_info::write(package, module.clone(), folder),
        _ => Ok(()),
    }
}

/// Where the bundle of `format` keeps its resources; none for a CLAP plugin outside macOS, which is one file.
fn resources(format: Format, bundle: &Path) -> Option<PathBuf> {
    let folder = bundle.join("Contents").join("Resources");
    match format {
        Format::Clap if cfg!(not(target_os = "macos")) => None,
        Format::Vst3 | Format::Clap => Some(folder),
    }
}

#[cfg(target_os = "macos")]
fn lay_out(
    package: &Package,
    format: Format,
    bundle: &Path,
    library: &Path,
) -> std::io::Result<()> {
    let contents = bundle.join("Contents");
    fs::create_dir_all(contents.join("MacOS"))?;
    fs::copy(library, contents.join("MacOS").join(&package.bundle_name))?;
    fs::write(contents.join("Info.plist"), info_plist(package, format))?;
    fs::write(contents.join("PkgInfo"), "BNDL????")
}

#[cfg(windows)]
fn lay_out(
    package: &Package,
    format: Format,
    bundle: &Path,
    library: &Path,
) -> std::io::Result<()> {
    match format {
        Format::Vst3 => {
            let binaries = bundle.join("Contents").join("x86_64-win");
            fs::create_dir_all(&binaries)?;
            fs::copy(
                library,
                binaries.join(format!("{}.vst3", package.bundle_name)),
            )?;
        }
        Format::Clap => {
            if let Some(parent) = bundle.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(library, bundle)?;
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn lay_out(
    package: &Package,
    format: Format,
    bundle: &Path,
    library: &Path,
) -> std::io::Result<()> {
    match format {
        Format::Vst3 => {
            // Rust's names for the architectures cargo-plugframe builds on are the ones `uname -m` gives.
            let binaries = bundle
                .join("Contents")
                .join(format!("{}-linux", std::env::consts::ARCH));
            fs::create_dir_all(&binaries)?;
            fs::copy(
                library,
                binaries.join(format!("{}.so", package.bundle_name)),
            )?;
        }
        Format::Clap => {
            if let Some(parent) = bundle.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(library, bundle)?;
        }
    }
    Ok(())
}

/// The binary of the package's bundle of `format`, the library a host loads of it.
pub(crate) fn binary_file(package: &Package, format: Format) -> PathBuf {
    let bundle = path(package, format);
    #[cfg(target_os = "macos")]
    return binary(package, &bundle);
    #[cfg(windows)]
    match format {
        Format::Vst3 => bundle
            .join("Contents")
            .join("x86_64-win")
            .join(format!("{}.vst3", package.bundle_name)),
        Format::Clap => bundle,
    }
    #[cfg(target_os = "linux")]
    match format {
        Format::Vst3 => bundle
            .join("Contents")
            .join(format!("{}-linux", std::env::consts::ARCH))
            .join(format!("{}.so", package.bundle_name)),
        Format::Clap => bundle,
    }
}

/// The binary of the macOS bundle `bundle` of the package.
#[cfg(target_os = "macos")]
pub(crate) fn binary(package: &Package, bundle: &Path) -> PathBuf {
    bundle
        .join("Contents")
        .join("MacOS")
        .join(&package.bundle_name)
}

/// Names the dynamic library `binary` `name`, in place of the path rustc linked it at, which a host has no use for:
/// before the bundle is signed, which renaming after undoes.
#[cfg(target_os = "macos")]
fn name_library(binary: &Path, name: &str) -> Result<(), BuildError> {
    command::run(
        Command::new("install_name_tool")
            .arg("-id")
            .arg(name)
            .arg(binary),
    )
    .map_err(BuildError::LibraryNotNamed)
}

/// Takes the local symbols out of `binary`, which CMake linked of the package's static library and the C++ glue and
/// cargo's `strip` does not reach, in a release build: a development build keeps them, and the debug map with them,
/// for a debugger. Before the bundle is signed, which stripping after undoes.
#[cfg(target_os = "macos")]
pub(crate) fn strip_locals(binary: &Path, build: &crate::cargo::Build) -> Result<(), BuildError> {
    if !build.release {
        return Ok(());
    }
    command::run(Command::new("strip").arg("-x").arg(binary)).map_err(BuildError::NotStripped)
}

/// Signs the bundle ad hoc, as macOS loads only signed code on Apple Silicon.
#[cfg(target_os = "macos")]
pub(crate) fn sign(bundle: &Path) -> Result<(), BuildError> {
    command::run(
        Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(bundle),
    )
    .map_err(BuildError::NotSigned)
}

#[cfg(not(target_os = "macos"))]
fn sign(_bundle: &Path) -> Result<(), BuildError> {
    Ok(())
}

/// `text` as XML, in an element or a quoted attribute, whose line breaks and tabs a reader keeps; the other control
/// characters, which XML has no way to write, are left out.
pub(crate) fn xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\n' | '\r' | '\t' => escaped.push_str(&format!("&#{};", u32::from(character))),
            character if character.is_control() => {}
            character => escaped.push(character),
        }
    }
    escaped
}

#[cfg(target_os = "macos")]
fn info_plist(package: &Package, format: Format) -> String {
    let name = xml(&package.bundle_name);
    let bundle_id = xml(&format!("{}.{}", package.bundle_id, format.extension()));
    let version = xml(&package.version);
    let copyright = package
        .copyright
        .as_deref()
        .map_or_else(String::new, |copyright| {
            format!(
                "\t<key>NSHumanReadableCopyright</key>\n\t<string>{}</string>\n",
                xml(copyright)
            )
        });
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>English</string>
	<key>CFBundleExecutable</key>
	<string>{name}</string>
	<key>CFBundleIdentifier</key>
	<string>{bundle_id}</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>{name}</string>
	<key>CFBundlePackageType</key>
	<string>BNDL</string>
	<key>CFBundleShortVersionString</key>
	<string>{version}</string>
	<key>CFBundleSignature</key>
	<string>????</string>
	<key>CFBundleVersion</key>
	<string>{version}</string>
{copyright}</dict>
</plist>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_vst3_bundle_of_a_plugin_that_describes_itself_has_a_module_info() {
        let module = module_info::tests::module();
        for (format, module, written) in [
            (Format::Vst3, Some(&module), true),
            (Format::Vst3, None, false),
            (Format::Clap, Some(&module), false),
        ] {
            let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
            let notices = folder.path().join("NOTICES");
            fs::write(&notices, "").expect("the test's temporary folder can be written");
            let mut package = crate::package::tests::package(None, None);
            package.resources = vec![notices];
            let resources = folder.path().join("Resources");
            fill_resources(&package, format, &resources, module)
                .expect("the test's temporary folder can be written");
            assert!(resources.join("NOTICES").exists());
            assert_eq!(resources.join("moduleinfo.json").exists(), written);
        }
    }
}
