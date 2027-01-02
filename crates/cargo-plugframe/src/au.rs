//! The AU bundle: the package's library built as a static library, then linked by CMake with plugframe-glue's C++ AU
//! glue and the AudioUnitSDK it carries, into `target/bundles/<name>.component`, signed ad hoc. Arm64 only, as the
//! other bundles are.
//!
//! `auval` finds an AU in the system's registry by its type, subtype and manufacturer, not by path, and pluginval looks
//! the codes of the bundle it is given up there too. The registry gives one bundle for codes that several declare, as a
//! release of the plugin installed in `/Library` does, so validating checks a copy of the bundle with codes of its
//! own: `<name> (validation).component`, whose property list names the manufacturer `PfVd` and a bundle identifier of
//! its own, signed ad hoc again. Its code is the build's. The copy is installed where the user's AUs are, in
//! `~/Library/Audio/Plug-Ins/Components`, where the registry sees it change, in place of a copy an earlier validation
//! left, and removed once auval and pluginval are done, so that hosts do not find it there.

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::bundle;
use crate::cargo;
use crate::command;
use crate::errors::{AuError, BuildError, Error, ManifestError};
use crate::glue;
use crate::package::{Au, AuKind, AuReplaced, AuReplacedFormat, Kind, Package};
use crate::pluginval;

const ARCHITECTURES: &str = "arm64";
/// What auval says of a unit the registry does not have.
const NOT_REGISTERED: &str = "didn't find the component";
/// How many times auval runs while the registry has not yet seen the bundle, and how long apart.
const REGISTRY_ATTEMPTS: u32 = 10;
const REGISTRY_WAIT: Duration = Duration::from_secs(1);
/// The user's AU folder, under the home folder.
const USER_COMPONENTS: &str = "Library/Audio/Plug-Ins/Components";
/// The manufacturer code of the copy validated, which no release of a plugin declares.
const VALIDATION_MANUFACTURER: &str = "PfVd";
/// What the copy validated adds to the bundle's name and to its bundle identifier.
const VALIDATION_NAME: &str = " (validation)";
const VALIDATION_ID: &str = ".validation";

/// The first four bytes of an icon file.
const ICON_MAGIC: [u8; 4] = *b"icns";

fn au(package: &Package) -> Result<&Au, ManifestError> {
    package.au.as_ref().ok_or(ManifestError::NoAu)
}

/// Builds the static library and the bundle, and signs it.
pub(crate) fn build(package: &Package, build: &cargo::Build) -> Result<(), Error> {
    let au = au(package)?;
    // Before the build, which a version CMake does not take would fail after.
    let version = package.glue_version()?;
    package.check_cmake_name()?;
    check_replaced(au, package.kind)?;
    let (replaced, replaced_parameters) = replaced_c(au, package.kind);
    let icon = au.icon.as_deref().map(check_icon).transpose()?;
    let glue = glue::folder(package, build)?;
    let library = cargo::build_static_library(package, build)?;
    let reload = glue::reload_library(&library, build)?;
    let cmake_build = package
        .target_directory
        .join("au-build")
        .join(&package.name);
    let source = glue.join("cpp/au");
    glue::clear_stale_build(&cmake_build, &source)?;
    let define = |name: &str, value: &str| format!("-D{name}={value}");
    write(
        package,
        build,
        icon,
        &cmake_build,
        Command::new("cmake")
            .arg("-S")
            .arg(&source)
            .arg("-B")
            .arg(&cmake_build)
            .arg(define(
                "PF_CARGO_PLUGFRAME_VERSION",
                glue::CARGO_PLUGFRAME_VERSION,
            ))
            .arg(define("PF_NAME", &package.bundle_name))
            .arg(define("PF_VENDOR", &au.vendor))
            .arg(define("PF_DESCRIPTION", &au.description))
            .arg(define(
                "PF_COPYRIGHT",
                package.copyright.as_deref().unwrap_or_default(),
            ))
            .arg(define("PF_BUNDLE_ID", &package.bundle_id))
            .arg(define("PF_VERSION", &version))
            .arg(define("PF_KIND", package.kind.name()))
            .arg(define("PF_AU_KIND", au.kind.map_or("", AuKind::name)))
            .arg(define("PF_SUBTYPE", &au.subtype))
            .arg(define("PF_MANUFACTURER", &au.manufacturer))
            .arg(define("PF_AU_REPLACED_C", &replaced))
            .arg(define("PF_AU_REPLACED_PARAMETERS_C", &replaced_parameters))
            .arg(define(
                "PF_ICON",
                &icon.unwrap_or_default().to_string_lossy(),
            ))
            .arg(define("PF_RUST_LIBRARY", &library.to_string_lossy()))
            .arg(define("PF_RELOAD_DYLIB", &reload))
            .arg(define("CMAKE_OSX_ARCHITECTURES", ARCHITECTURES))
            .arg(define("CMAKE_BUILD_TYPE", "Release")),
    )
}

/// Configures `cmake_build` with `configure`, which this gives the folder to put the bundle in, builds the bundle there
/// and completes it, with the manifest's icon under the name `icon`, before it takes the place of the one built before.
fn write(
    package: &Package,
    build: &cargo::Build,
    icon: Option<&OsStr>,
    cmake_build: &Path,
    configure: &mut Command,
) -> Result<(), Error> {
    let au = au(package)?;
    let failed = |path: &Path, error| {
        BuildError::BundleNotWritten {
            bundle: path.to_owned(),
            error,
        }
        .into()
    };
    bundle::replace(&path(package), failed, |next| {
        let folder = next.parent().unwrap_or(Path::new("."));
        command::run(configure.arg(format!(
            "-DPF_BUNDLE_DIRECTORY={}",
            folder.to_string_lossy()
        )))
        .map_err(AuError::CMake)?;
        command::run(Command::new("cmake").arg("--build").arg(cmake_build).args([
            "--config",
            "Release",
            "--parallel",
        ]))
        .map_err(AuError::CMake)?;
        let binary = bundle::binary(package, next);
        bundle::strip_locals(&binary, build)?;
        bundle::note_folders(package, build, &binary, &path(package))?;
        let resources = next.join("Contents").join("Resources");
        bundle::copy_resources(package, &resources)?;
        if let (Some(icon), Some(name)) = (&au.icon, icon) {
            fs::create_dir_all(&resources)
                .and_then(|()| bundle::copy_resource(icon, &resources.join(name)))
                .map_err(|error| AuError::IconNotCopied {
                    icon: icon.clone(),
                    error,
                })?;
        }
        bundle::sign(next)?;
        Ok(())
    })
}

/// The name of the file `icon`, which the bundle has it under; an error where it cannot be read or is not an icon file.
fn check_icon(icon: &Path) -> Result<&OsStr, AuError> {
    let mut first = [0; ICON_MAGIC.len()];
    let read = fs::File::open(icon).and_then(|mut file| file.read_exact(&mut first));
    match read {
        // Shorter than its first four bytes, it is no icon file.
        Err(error) if error.kind() != std::io::ErrorKind::UnexpectedEof => {
            Err(AuError::IconNotRead {
                icon: icon.to_path_buf(),
                error,
            })
        }
        Ok(()) if first == ICON_MAGIC => Ok(icon.file_name().unwrap_or_default()),
        _ => Err(AuError::NotIcon(icon.to_path_buf())),
    }
}

/// Where the bundle is built.
pub(crate) fn path(package: &Package) -> PathBuf {
    package
        .target_directory
        .join("bundles")
        .join(format!("{}.component", package.bundle_name))
}

/// The type of the unit the glue builds for a plugin of `kind`, as its property list declares it: `au_kind`'s, where the
/// manifest gives one.
pub(crate) fn unit_type(kind: Kind, au_kind: Option<AuKind>) -> &'static str {
    match (au_kind, kind) {
        (Some(AuKind::Generator), _) => "augn",
        (Some(AuKind::Effect), _) | (None, Kind::Effect) => "aufx",
        (None, Kind::MidiControlledEffect) => "aumf",
        (None, Kind::Instrument) => "aumu",
        (None, Kind::MidiEffect) => "aumi",
    }
}

/// The codes of `replaced`, an older plugin of the unit `au` of a plugin of `kind`: its type, subtype and manufacturer.
fn replaced_codes<'a>(replaced: &'a AuReplaced, au: &Au, kind: Kind) -> [&'a str; 3] {
    [
        replaced
            .unit_type
            .as_deref()
            .unwrap_or_else(|| unit_type(kind, au.kind)),
        &replaced.subtype,
        &replaced.manufacturer,
    ]
}

/// An error where the manifest lists the unit itself among the older plugins, or an older one twice.
fn check_replaced(au: &Au, kind: Kind) -> Result<(), AuError> {
    let own = [unit_type(kind, au.kind), &au.subtype, &au.manufacturer];
    let mut seen = Vec::new();
    for replaced in &au.replaces {
        let codes = replaced_codes(replaced, au, kind);
        if replaced.format == AuReplacedFormat::Au && codes == own {
            return Err(AuError::ReplacesItself(codes.map(str::to_owned)));
        }
        if seen.contains(&(replaced.format, codes)) {
            return Err(AuError::ReplacedTwice(codes.map(str::to_owned)));
        }
        seen.push((replaced.format, codes));
    }
    Ok(())
}

/// The older plugins as the elements of a C array of `AudioUnitOtherPluginDesc`, and their parameters as those of one
/// of `PF_ReplacedParameter`: the plugin's index in the first array, the parameter's number there and the id of the
/// plugin's.
fn replaced_c(au: &Au, kind: Kind) -> (String, String) {
    let (mut plugins, mut parameters) = (String::new(), String::new());
    for (index, replaced) in au.replaces.iter().enumerate() {
        let format = match replaced.format {
            AuReplacedFormat::Au => "kOtherPluginFormat_AU",
            AuReplacedFormat::Vst => "kOtherPluginFormat_kVST",
        };
        let [unit_type, subtype, manufacturer] = replaced_codes(replaced, au, kind);
        plugins.push_str(&format!(
            "{{ {format}, {{ '{unit_type}', '{subtype}', '{manufacturer}' }} }}, "
        ));
        for (number, id) in &replaced.parameters {
            parameters.push_str(&format!("{{ {index}, {number}u, {} }}, ", c_string(id)));
        }
    }
    (plugins, parameters)
}

/// `text` as a C string literal, any byte but a letter, a digit or an underscore as its octal escape, so that neither C
/// nor CMake reads one as its own.
fn c_string(text: &str) -> String {
    let mut literal = String::from("\"");
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            literal.push(char::from(byte));
        } else {
            literal.push_str(&format!("\\{byte:03o}"));
        }
    }
    literal.push('"');
    literal
}

/// The codes the registry knows the copy validated by: its type, subtype and the validation manufacturer.
fn codes(au: &Au, kind: Kind) -> [&str; 3] {
    [
        unit_type(kind, au.kind),
        au.subtype.as_str(),
        VALIDATION_MANUFACTURER,
    ]
}

/// Installs a copy of the bundle for validating in the user's AU folder, runs `auval` and pluginval on it and removes
/// it again; an error unless both pass.
pub(crate) fn validate(package: &Package) -> Result<(), Error> {
    let au = au(package)?;
    let bundle = path(package);
    if !bundle.exists() {
        return Err(AuError::NotBuilt.into());
    }
    crate::hot_reload::refuse_shell(&bundle::binary(package, &bundle))?;
    let installed = install(package, &bundle)?;
    // pluginval reads the copy's codes and loads the AU the registry has of them, which is the copy.
    let result = run_auval(au, package.kind)
        .map_err(Error::from)
        .and_then(|()| pluginval::validate(package, &installed).map_err(Error::from));
    concluded(result, &installed)
}

/// `result`, what the validators say of the plugin by its copy `copy`, once the copy is removed. It stands where the copy
/// cannot be, which a note then names.
fn concluded(result: Result<(), Error>, copy: &Path) -> Result<(), Error> {
    match fs::remove_dir_all(copy) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            let left = AuError::ValidatedLeft {
                copy: copy.to_path_buf(),
                error,
            };
            crate::note(&left.to_string());
        }
        _ => {}
    }
    result
}

/// Installs a copy of `bundle` with the validation codes in the user's AU folder, in place of one an earlier
/// validation left; where it is.
fn install(package: &Package, bundle: &Path) -> Result<PathBuf, Error> {
    let home = std::env::var_os("HOME").ok_or(AuError::NoHome)?;
    let components = PathBuf::from(home).join(USER_COMPONENTS);
    let installed = components.join(format!(
        "{}{VALIDATION_NAME}.component",
        package.bundle_name
    ));
    copy_validated(bundle, &installed, &package.bundle_id)?;
    Ok(installed)
}

/// Copies `bundle` to `installed`, in place of a copy there, with the validation's codes and `bundle_id` with the
/// validation's suffix, signed. A copy that fails is removed: one left with the release's codes, as before it is
/// recoded, is a unit hosts would find in place of the release.
fn copy_validated(bundle: &Path, installed: &Path, bundle_id: &str) -> Result<(), Error> {
    let installing =
        |result: std::io::Result<()>| result.map_err(|error| AuError::NotInstalled(error.into()));
    if installed.exists() {
        installing(fs::remove_dir_all(installed))?;
    }
    if let Some(components) = installed.parent() {
        installing(fs::create_dir_all(components))?;
    }
    let copied = command::run(Command::new("ditto").arg(bundle).arg(installed))
        .map_err(AuError::NotInstalled)
        .and_then(|()| recode(installed, bundle_id))
        .map_err(Error::from)
        .and_then(|()| bundle::sign(installed).map_err(Error::from));
    let Err(error) = copied else {
        return Ok(());
    };
    match fs::remove_dir_all(installed) {
        Ok(()) => Err(error),
        Err(removal) if removal.kind() == std::io::ErrorKind::NotFound => Err(error),
        Err(removal) => Err(AuError::CopyLeft {
            error: Box::new(error),
            copy: installed.to_path_buf(),
            removal,
        }
        .into()),
    }
}

/// Gives the unit `bundle` declares the validation manufacturer, and the bundle the identifier `bundle_id` with the
/// validation's suffix, so that no installed bundle declares the same.
fn recode(bundle: &Path, bundle_id: &str) -> Result<(), AuError> {
    let plist = bundle.join("Contents/Info.plist");
    command::run(
        Command::new("plutil")
            .args([
                "-replace",
                "AudioComponents.0.manufacturer",
                "-string",
                VALIDATION_MANUFACTURER,
            ])
            .arg(&plist),
    )
    .map_err(AuError::NotRecoded)?;
    command::run(
        Command::new("plutil")
            .args(["-replace", "CFBundleIdentifier", "-string"])
            .arg(format!("{bundle_id}{VALIDATION_ID}"))
            .arg(&plist),
    )
    .map_err(AuError::NotRecoded)
}

/// Runs `auval` on the copy validated once the registry has it, and prints what it says.
fn run_auval(au: &Au, kind: Kind) -> Result<(), AuError> {
    let unit = codes(au, kind);
    // The registry takes a moment to see the bundle installed; until then auval does not find the unit.
    for _ in 1..REGISTRY_ATTEMPTS {
        let output = Command::new("auval")
            .arg("-v")
            .args(unit)
            .output()
            .map_err(|error| AuError::AuvalNotRun(error.into()))?;
        if !String::from_utf8_lossy(&output.stdout).contains(NOT_REGISTERED) {
            #[expect(
                clippy::disallowed_methods,
                reason = "what auval says is the command's output"
            )]
            std::io::stdout()
                .write_all(&output.stdout)
                .map_err(AuError::NotPrinted)?;
            return if output.status.success() {
                Ok(())
            } else {
                Err(AuError::Auval)
            };
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "nothing signals that the registry has the bundle"
        )]
        thread::sleep(REGISTRY_WAIT);
    }
    command::run(Command::new("auval").arg("-v").args(unit)).map_err(AuError::AuvalNotRun)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a bundle in `folder` whose property list names the identifier `org.plugframe.probe` and declares a unit of
    /// the subtype `Prob` and the manufacturer `Plgf`.
    fn component(folder: &Path) -> PathBuf {
        let bundle = folder.join("Probe.component");
        let contents = bundle.join("Contents");
        fs::create_dir_all(&contents).expect("the test's temporary folder can be written");
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleIdentifier</key>
	<string>org.plugframe.probe</string>
	<key>AudioComponents</key>
	<array>
		<dict>
			<key>type</key>
			<string>aufx</string>
			<key>subtype</key>
			<string>Prob</string>
			<key>manufacturer</key>
			<string>Plgf</string>
			<key>version</key>
			<integer>256</integer>
		</dict>
	</array>
</dict>
</plist>
"#;
        fs::write(contents.join("Info.plist"), plist)
            .expect("the test's temporary folder can be written");
        bundle
    }

    /// The value at `key` of the property list of `bundle`.
    fn value(bundle: &Path, key: &str) -> String {
        let output = Command::new("plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(bundle.join("Contents/Info.plist"))
            .output()
            .expect("plutil runs");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// A unit of the subtype `Prob` and the manufacturer `Plgf`, of `kind` where the manifest gives one.
    fn unit(kind: Option<AuKind>) -> Au {
        Au {
            kind,
            subtype: "Prob".to_owned(),
            manufacturer: "Plgf".to_owned(),
            vendor: "plugframe".to_owned(),
            description: "Probe".to_owned(),
            replaces: Vec::new(),
            icon: None,
        }
    }

    #[test]
    fn a_failed_cmake_run_keeps_the_previous_bundle() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let mut package = crate::package::tests::package(Some(unit(None)), None);
        package.target_directory = folder.path().to_owned();
        let old = path(&package).join("old");
        fs::create_dir_all(path(&package)).expect("the test's temporary folder can be written");
        fs::write(&old, "complete").expect("the test's temporary folder can be written");
        assert!(matches!(
            write(
                &package,
                &cargo::Build::default(),
                None,
                &folder.path().join("au-build"),
                &mut Command::new("false"),
            ),
            Err(Error::Au(AuError::CMake(_)))
        ));
        assert_eq!(fs::read(&old).ok().as_deref(), Some(&b"complete"[..]));
    }

    #[test]
    fn auval_checks_the_unit_of_the_plugin_s_kind_or_the_manifest_s() {
        for (kind, au_kind, unit_type) in [
            (Kind::Effect, None, "aufx"),
            (Kind::MidiControlledEffect, None, "aumf"),
            (Kind::MidiControlledEffect, Some(AuKind::Effect), "aufx"),
            (Kind::Instrument, None, "aumu"),
            (Kind::Instrument, Some(AuKind::Generator), "augn"),
            (Kind::MidiEffect, None, "aumi"),
        ] {
            assert_eq!(codes(&unit(au_kind), kind), [unit_type, "Prob", "PfVd"]);
        }
    }

    #[test]
    fn the_older_plugins_are_told_the_glue_by_their_codes_and_parameters() {
        let older = |unit_type: Option<&str>, subtype: &str| AuReplaced {
            format: AuReplacedFormat::Au,
            unit_type: unit_type.map(str::to_owned),
            subtype: subtype.to_owned(),
            manufacturer: "Plgf".to_owned(),
            parameters: vec![(3, "out-gain".to_owned()), (7, "mix".to_owned())],
        };
        let vst = AuReplaced {
            format: AuReplacedFormat::Vst,
            parameters: Vec::new(),
            ..older(Some("aufx"), "Prob")
        };
        let au = |replaces| Au {
            replaces,
            ..unit(None)
        };
        // A VST2 plugin's codes may be the unit's own, and so may an older unit's but for its type.
        let listed = au(vec![
            older(None, "OldP"),
            vst.clone(),
            older(Some("aumf"), "Prob"),
        ]);
        assert!(check_replaced(&listed, Kind::Effect).is_ok());
        let (plugins, parameters) = replaced_c(&listed, Kind::Effect);
        assert_eq!(
            plugins,
            "{ kOtherPluginFormat_AU, { 'aufx', 'OldP', 'Plgf' } }, \
             { kOtherPluginFormat_kVST, { 'aufx', 'Prob', 'Plgf' } }, \
             { kOtherPluginFormat_AU, { 'aumf', 'Prob', 'Plgf' } }, "
        );
        assert_eq!(
            parameters,
            r#"{ 0, 3u, "out\055gain" }, { 0, 7u, "mix" }, { 2, 3u, "out\055gain" }, { 2, 7u, "mix" }, "#
        );
        assert!(matches!(
            check_replaced(&au(vec![older(None, "Prob")]), Kind::Effect),
            Err(AuError::ReplacesItself(_))
        ));
        let twice = au(vec![older(None, "OldP"), older(Some("aufx"), "OldP")]);
        assert!(matches!(
            check_replaced(&twice, Kind::Effect),
            Err(AuError::ReplacedTwice(_))
        ));
    }

    #[test]
    fn an_icon_that_cannot_be_read_or_is_no_icon_file_is_refused() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        for (name, bytes, taken) in [
            ("icon.icns", &b"icns\0\0\0\x08"[..], true),
            ("icon.png", b"\x89PNG\r\n\x1a\n", false),
            ("short.icns", b"icn", false),
        ] {
            let icon = folder.path().join(name);
            fs::write(&icon, bytes).expect("the test's temporary folder can be written");
            match check_icon(&icon) {
                Ok(file) => assert!(taken && file == name, "{name}"),
                Err(AuError::NotIcon(refused)) => assert!(!taken && refused == icon, "{name}"),
                Err(error) => panic!("{name}: {error}"),
            }
        }
        for unread in ["missing.icns", ""] {
            assert!(
                matches!(
                    check_icon(&folder.path().join(unread)),
                    Err(AuError::IconNotRead { .. })
                ),
                "{unread:?}"
            );
        }
    }

    #[test]
    fn a_copy_that_cannot_be_removed_leaves_what_the_validators_say() {
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let copy = component(folder.path());
        let contents = copy.join("Contents");
        let set_mode = |mode| {
            fs::set_permissions(&contents, fs::Permissions::from_mode(mode))
                .expect("the test's folder is its own");
        };
        set_mode(0o555);
        let passed = concluded(Ok(()), &copy);
        let failed = concluded(Err(AuError::Auval.into()), &copy);
        set_mode(0o755);
        assert!(copy.exists() && passed.is_ok());
        assert!(matches!(failed, Err(Error::Au(AuError::Auval))));
        assert!(concluded(Ok(()), &copy).is_ok());
        assert!(!copy.exists());
    }

    #[test]
    fn a_copy_that_cannot_be_recoded_is_removed() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let bundle = component(folder.path());
        fs::remove_file(bundle.join("Contents/Info.plist"))
            .expect("the test's temporary folder can be written");
        let installed = folder
            .path()
            .join("Components/Probe (validation).component");
        assert!(matches!(
            copy_validated(&bundle, &installed, "org.plugframe.probe"),
            Err(Error::Au(AuError::NotRecoded(_)))
        ));
        assert!(!installed.exists());
    }

    #[test]
    fn the_copy_validated_declares_the_validation_manufacturer_and_an_identifier_of_its_own() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let bundle = component(folder.path());
        recode(&bundle, "org.plugframe.probe").expect("plutil runs");
        assert_eq!(
            [
                value(&bundle, "AudioComponents.0.type"),
                value(&bundle, "AudioComponents.0.subtype"),
                value(&bundle, "AudioComponents.0.manufacturer"),
                value(&bundle, "CFBundleIdentifier"),
            ],
            ["aufx", "Prob", "PfVd", "org.plugframe.probe.validation"]
        );
    }
}
