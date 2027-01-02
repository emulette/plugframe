//! Cargo, run from the workspace root.

use std::env;
use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::errors::{BuildError, MetadataError, StepError};
use crate::package::Package;

/// What the build of a VST3 or CLAP bundle sets, which plugframe-glue's build script reads to leave its C ABI out.
const BUNDLE: &str = "PLUGFRAME_BUNDLE";

/// What has rustc write the paths `remaps` names in place of the folders' only where the code names them.
const MACRO_SCOPE: &str = "--remap-path-scope=macro";

/// What the script of `FLAGS_SCRIPT` passes on: the flags cargo gives rustc, and the target features they make.
const TOLD_FLAGS: &str = "PLUGFRAME_RUSTFLAGS";
#[cfg(windows)]
const TOLD_FEATURES: &str = "PLUGFRAME_TARGET_FEATURES";

/// The separator of the flags `CARGO_ENCODED_RUSTFLAGS` holds.
const ENCODED_SEPARATOR: &str = "\u{1f}";

/// The cargo that ran cargo-plugframe, or the one on the path.
pub(crate) fn program() -> OsString {
    env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// The target triple of this machine, as the cargo that builds in `folder` names it.
pub(crate) fn host(folder: &Path) -> Result<String, StepError> {
    let output = Command::new(program())
        .arg("-vV")
        .current_dir(folder)
        .output()?;
    if !output.status.success() {
        return Err(StepError::Status(output.status));
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .ok_or(StepError::NoHost)
}

/// How cargo builds the library, as the command line asks.
#[derive(Default)]
pub(crate) struct Build {
    /// With the release profile.
    pub(crate) release: bool,
    /// The package's features to build with, as `--features` takes them.
    pub(crate) features: Option<String>,
    /// With the lockfile as it is, as `--locked` asks.
    pub(crate) locked: bool,
    /// For a hot reload shell, as `--hot-reload` asks: as `cargo build` builds it, which the shell loads again, and
    /// with nothing of cargo-plugframe's own that would have the next `cargo build` build every crate again.
    pub(crate) hot_reload: bool,
}

/// `cargo metadata`'s JSON of the package's workspace with its dependencies resolved with the features `build` gives,
/// which may bring some in, and with the lockfile as it is when `build` asks for that.
pub(crate) fn metadata(package: &Package, build: &Build) -> Result<Value, MetadataError> {
    let mut command = Command::new(program());
    command
        .args(["metadata", "--format-version", "1"])
        .current_dir(&package.workspace_root);
    if let Some(features) = &build.features {
        command.args(["--features", &member_features(&package.name, features)]);
    }
    if build.locked {
        command.arg("--locked");
    }
    let output = command
        .output()
        .map_err(|error| MetadataError::NotRun(error.into()))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(MetadataError::Dependencies(said));
    }
    serde_json::from_slice(&output.stdout).map_err(MetadataError::NotJson)
}

/// `features`, as `--features` takes them for the package `name` alone, as `cargo metadata` takes them from the workspace
/// root, which selects no package: each of the package's own as `<name>/<feature>`, and a dependency's
/// (`<dependency>/<feature>`) as it is.
fn member_features(name: &str, features: &str) -> String {
    features
        .split([',', ' '])
        .filter(|feature| !feature.is_empty())
        .map(|feature| {
            if feature.contains('/') {
                feature.to_owned()
            } else {
                format!("{name}/{feature}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Builds the package's library as `build` says, for a VST3 or CLAP bundle: without plugframe-glue's C ABI, which
/// the bundle takes nothing of, unless for a hot reload shell. Returns the path of its dynamic library.
pub(crate) fn build_library(package: &Package, build: &Build) -> Result<PathBuf, BuildError> {
    built(
        package,
        build,
        &format!("{DLL_PREFIX}{}{DLL_SUFFIX}", package.library),
        !build.hot_reload,
    )
}

/// Builds the package's library as `build` says; returns the path of its static library, which the C++ glue links.
pub(crate) fn build_static_library(
    package: &Package,
    build: &Build,
) -> Result<PathBuf, BuildError> {
    #[cfg(unix)]
    let name = format!("lib{}.a", package.library);
    #[cfg(windows)]
    let name = format!("{}.lib", package.library);
    built(package, build, &name, false)
}

/// Builds the package's library, for a VST3 or CLAP bundle as `bundle` says; returns the file named `name` cargo says
/// it built of it, wherever the build's target and profile put it. The paths of the sources it writes in the library
/// are of this machine's folders no more (`source_folders`): in a release build all of them, in a development build
/// those its code names, as a panic's location, its debug information left for a debugger to find the sources by; for a
/// hot reload shell, which is never given out, as `cargo build` writes them. Cargo's diagnostics go to the terminal as
/// they come.
fn built(
    package: &Package,
    build: &Build,
    name: &str,
    bundle: bool,
) -> Result<PathBuf, BuildError> {
    let mut command = Command::new(program());
    if bundle {
        command.env(BUNDLE, "1");
    } else {
        command.env_remove(BUNDLE);
    }
    if !build.hot_reload {
        with_remaps(&mut command, package, build)?;
    }
    command
        .args([
            "build",
            "--package",
            &package.name,
            "--lib",
            "--message-format=json-render-diagnostics",
        ])
        .current_dir(&package.workspace_root);
    if build.release {
        command.arg("--release");
    }
    if let Some(features) = &build.features {
        command.args(["--features", features]);
    }
    if build.locked {
        command.arg("--locked");
    }
    artifact(&mut command, &package.library, name)
}

/// Builds the hot reload shell whose manifest is `manifest`, into `target_directory`, with the configuration cargo finds
/// from `workspace_root`, as the library it loads is built; returns its dynamic library, `library` its name.
pub(crate) fn build_shell(
    workspace_root: &Path,
    manifest: &Path,
    target_directory: &Path,
    library: &str,
) -> Result<PathBuf, BuildError> {
    artifact(
        &mut shell_build(workspace_root, manifest, target_directory),
        library,
        &format!("{DLL_PREFIX}{library}{DLL_SUFFIX}"),
    )
}

/// The command `build_shell` runs.
fn shell_build(workspace_root: &Path, manifest: &Path, target_directory: &Path) -> Command {
    let mut command = Command::new(program());
    command.env_remove(BUNDLE);
    command
        .args(["build", "--lib", "--message-format=json-render-diagnostics"])
        .arg("--manifest-path")
        .arg(manifest)
        .arg("--target-dir")
        .arg(target_directory)
        .current_dir(workspace_root);
    command
}

/// Runs the build `command`, which writes cargo's messages as JSON, its diagnostics going to the terminal as they
/// come; returns the file named `name` cargo says it built of the target `target`.
fn artifact(command: &mut Command, target: &str, name: &str) -> Result<PathBuf, BuildError> {
    messages(command)?
        .iter()
        .filter(|message| {
            message["reason"] == "compiler-artifact" && message["target"]["name"] == target
        })
        .filter_map(|message| message["filenames"].as_array())
        .flatten()
        .filter_map(|file| file.as_str().map(PathBuf::from))
        .find(|file| file.file_name().is_some_and(|file_name| file_name == name))
        .ok_or_else(|| BuildError::NoLibrary(name.to_owned()))
}

/// Runs the build `command`, which writes cargo's messages as JSON, its diagnostics going to the terminal as they
/// come; returns the messages.
fn messages(command: &mut Command) -> Result<Vec<Value>, BuildError> {
    command.stderr(Stdio::inherit());
    let output = command
        .output()
        .map_err(|error| BuildError::Cargo(error.into()))?;
    if !output.status.success() {
        return Err(BuildError::Cargo(StepError::Status(output.status)));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect())
}

/// Gives the build `command` the flags that write the paths of the sources as `built` says, before the user's own, so
/// that rustc takes a remap of the user's over these where both match.
fn with_remaps(command: &mut Command, package: &Package, build: &Build) -> Result<(), BuildError> {
    let Some(user) = user_rustflags(package)? else {
        crate::note(
            "cargo builds for several targets, each with rustc flags of its own: the library keeps the paths of the sources on this machine",
        );
        return Ok(());
    };
    let mut flags = remaps(&source_folders(package, build)?);
    // rustc takes the scope once: the user's, where the user gives one.
    if !build.release && !user.contains("--remap-path-scope") {
        flags.push(MACRO_SCOPE.to_owned());
    }
    if !user.is_empty() {
        flags.push(user);
    }
    command.env("CARGO_ENCODED_RUSTFLAGS", flags.join(ENCODED_SEPARATOR));
    Ok(())
}

/// The flags `ask_rustflags` has cargo say. `None` where cargo builds for several targets whose flags differ, as
/// `CARGO_ENCODED_RUSTFLAGS` gives all of them the same.
fn user_rustflags(package: &Package) -> Result<Option<String>, BuildError> {
    let messages = messages(&mut ask_rustflags(package)?)?;
    Ok(told(&messages, TOLD_FLAGS))
}

/// Whether the package's library is built with the C runtime in it, as `-C target-feature=+crt-static` asks, in place of
/// the Visual C++ Redistributable's.
#[cfg(windows)]
pub(crate) fn has_static_runtime(package: &Package) -> Result<bool, BuildError> {
    let messages = messages(&mut ask_rustflags(package)?)?;
    Ok(is_runtime_static(&messages))
}

/// Whether the features the script of `FLAGS_SCRIPT` passed on, in cargo's `messages`, have the C runtime in the library.
#[cfg(windows)]
fn is_runtime_static(messages: &[Value]) -> bool {
    told(messages, TOLD_FEATURES)
        .is_some_and(|features| features.split(',').any(|feature| feature == "crt-static"))
}

/// The command that has cargo say the flags it gives rustc for the package, apart by `ENCODED_SEPARATOR`: of the
/// environment or, where that gives none, of the configuration's tables that hold for the target it builds for.
/// `CARGO_ENCODED_RUSTFLAGS` takes the place of them all, so what is added there has to come with them.
///
/// Cargo has no stable command that says them, but tells them to build scripts: a crate with nothing else in it is built
/// for its script to pass them on.
fn ask_rustflags(package: &Package) -> Result<Command, BuildError> {
    let folder = package.target_directory.join("plugframe-rustflags");
    let manifest = folder.join("Cargo.toml");
    let written = || {
        fs::create_dir_all(&folder)?;
        write_changed(&manifest, FLAGS_MANIFEST)?;
        write_changed(&folder.join("build.rs"), FLAGS_SCRIPT)?;
        write_changed(&folder.join("lib.rs"), "//! Nothing.\n")
    };
    written().map_err(|error| BuildError::FlagsNotAsked {
        folder: folder.clone(),
        error,
    })?;
    let mut command = Command::new(program());
    command
        .args([
            "check",
            "--quiet",
            "--message-format=json-render-diagnostics",
        ])
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&package.target_directory)
        // Cargo reads the configuration from here.
        .current_dir(&package.workspace_root);
    Ok(command)
}

/// The manifest of the crate `ask_rustflags` builds: a workspace of its own, which the package's does not take in.
const FLAGS_MANIFEST: &str = "\
# Written by cargo plugframe, to ask cargo for the flags it gives rustc.
[package]
name = \"plugframe-rustflags\"
version = \"0.0.0\"
edition = \"2024\"
publish = false

[lib]
path = \"lib.rs\"

[workspace]
";

/// Its build script.
const FLAGS_SCRIPT: &str = "\
//! Passes on the flags cargo gives rustc, and the target features they make.

fn main() {
    println!(
        \"cargo::rustc-env=PLUGFRAME_RUSTFLAGS={}\",
        std::env::var(\"CARGO_ENCODED_RUSTFLAGS\").unwrap_or_default()
    );
    println!(
        \"cargo::rustc-env=PLUGFRAME_TARGET_FEATURES={}\",
        std::env::var(\"CARGO_CFG_TARGET_FEATURE\").unwrap_or_default()
    );
}
";

/// Writes `text` to `file` unless it holds it already, as cargo builds a crate again whose files are newer.
fn write_changed(file: &Path, text: &str) -> io::Result<()> {
    if fs::read(file).is_ok_and(|held| held == text.as_bytes()) {
        return Ok(());
    }
    fs::write(file, text)
}

/// What the script of `FLAGS_SCRIPT` passed on as `name`, in cargo's `messages`: one for each target cargo builds for.
/// `None` where they differ.
fn told(messages: &[Value], name: &str) -> Option<String> {
    let mut told = messages
        .iter()
        .filter(|message| message["reason"] == "build-script-executed")
        .filter_map(|message| message["env"].as_array())
        .flatten()
        .filter(|variable| variable[0] == name)
        .filter_map(|variable| variable[1].as_str());
    let first = told.next().unwrap_or_default();
    told.all(|other| other == first).then(|| first.to_owned())
}

/// A folder of this machine the library's sources lie in, and what their paths start with in its place.
pub(crate) struct SourceFolder {
    pub(crate) path: PathBuf,
    name: String,
}

/// The folders of the package's sources, as `cargo metadata` and cargo's home folder name them, a folder after those it
/// lies in.
pub(crate) fn source_folders(
    package: &Package,
    build: &Build,
) -> Result<Vec<SourceFolder>, BuildError> {
    let metadata = metadata(package, build).map_err(BuildError::Metadata)?;
    Ok(folders_of(
        &metadata,
        &package.workspace_root,
        cargo_home().as_deref(),
    ))
}

/// The folders of the sources `metadata` names, of the workspace at `workspace` and with cargo's home folder at
/// `cargo_home`: these two as `.` and `cargo`; outside them the target folder, where build scripts write code, as
/// `target`, a package named by its path as the package's name, and the folder a registry's packages are vendored in as
/// `vendor`.
fn folders_of(metadata: &Value, workspace: &Path, cargo_home: Option<&Path>) -> Vec<SourceFolder> {
    let outside = |path: &Path| {
        !path.starts_with(workspace) && !cargo_home.is_some_and(|home| path.starts_with(home))
    };
    let targets = ["target_directory", "build_directory"]
        .into_iter()
        .filter_map(|folder| metadata[folder].as_str())
        .map(|folder| (Path::new(folder), "target"));
    let packages = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|package| {
            let folder = Path::new(package["manifest_path"].as_str()?).parent()?;
            if package["source"].is_null() {
                Some((folder, package["name"].as_str()?))
            } else {
                Some((folder.parent()?, "vendor"))
            }
        });
    let mut folders: Vec<(&Path, &str)> = targets
        .chain(packages)
        .filter(|(path, _)| outside(path))
        .chain(cargo_home.map(|home| (home, "cargo")))
        .chain([(workspace, ".")])
        .collect();
    // rustc takes the last that matches: that of the innermost folder.
    folders.sort_by_key(|(path, _)| path.components().count());
    let mut named: Vec<SourceFolder> = Vec::new();
    for (path, name) in folders {
        if named.iter().all(|folder| folder.path != path) {
            named.push(SourceFolder {
                path: path.to_owned(),
                name: name.to_owned(),
            });
        }
    }
    named
}

/// Cargo's home folder: `CARGO_HOME`, from the current folder if it is relative, or `.cargo` in the user's home
/// folder.
fn cargo_home() -> Option<PathBuf> {
    if let Some(home) = env::var_os("CARGO_HOME").filter(|home| !home.is_empty()) {
        return std::path::absolute(home).ok();
    }
    let user = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    env::var_os(user)
        .filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join(".cargo"))
}

/// The flags that write the paths of the sources in `folders` from each folder's name on, in place of the folder.
fn remaps(folders: &[SourceFolder]) -> Vec<String> {
    folders
        .iter()
        .map(|SourceFolder { path, name }| {
            format!("--remap-path-prefix={}={name}", path.to_string_lossy())
        })
        .collect()
}

/// `text` as a TOML basic string.
pub(crate) fn toml_string(text: &str) -> String {
    let mut quoted = String::from('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            character if character.is_control() => {
                quoted.push_str(&format!("\\u{:04X}", u32::from(character)));
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::glue::tests::write_package;

    /// The remaps of a workspace at `/w/plugin`, with cargo's home folder at `/h` and what `metadata` names.
    fn remapped(metadata: &Value) -> Vec<String> {
        remaps(&folders_of(
            metadata,
            Path::new("/w/plugin"),
            Some(Path::new("/h")),
        ))
    }

    #[test]
    fn the_sources_paths_are_written_from_their_folders_names_on() {
        let package = |name: &str, source: Option<&str>, folder: &str| json!({ "name": name, "source": source, "manifest_path": format!("{folder}/Cargo.toml") });
        assert_eq!(
            remapped(&json!({
                "target_directory": "/w/plugin/target",
                "build_directory": "/w/plugin/target",
                "packages": [
                    package("plugin", None, "/w/plugin"),
                    package("log", Some("registry"), "/h/registry/src/log-0.4.0"),
                ],
            })),
            [
                "--remap-path-prefix=/h=cargo",
                "--remap-path-prefix=/w/plugin=."
            ],
            "what lies in the two folders has no remap of its own"
        );
        assert_eq!(
            remapped(&json!({
                "target_directory": "/t",
                "build_directory": "/b",
                "packages": [
                    package("product", None, "/w"),
                    package("dsp", None, "/w/shared/dsp"),
                    package("log", Some("registry"), "/v/log"),
                    package("libm", Some("registry"), "/v/libm"),
                ],
            })),
            [
                "--remap-path-prefix=/t=target",
                "--remap-path-prefix=/b=target",
                "--remap-path-prefix=/w=product",
                "--remap-path-prefix=/v=vendor",
                "--remap-path-prefix=/h=cargo",
                "--remap-path-prefix=/w/plugin=.",
                "--remap-path-prefix=/w/shared/dsp=dsp",
            ],
            "a folder after the one it lies in, as rustc takes the last that matches"
        );
    }

    #[test]
    fn the_user_s_flags_are_the_ones_cargo_takes_of_the_workspace_s_configuration() {
        let workspace = tempfile::tempdir().expect("the test's temporary folder can be written");
        let mut package = crate::package::tests::package(None, None);
        package.workspace_root = workspace.path().to_owned();
        package.target_directory = workspace.path().join("target");
        let configuration = workspace.path().join(".cargo");
        fs::create_dir(&configuration).expect("the test's temporary folder can be written");
        let flags = |text: &str| {
            fs::write(configuration.join("config.toml"), text)
                .expect("the test's temporary folder can be written");
            let mut command = ask_rustflags(&package).expect("the crate that asks can be written");
            // Without the flags the tests are built with, which take the place of the configuration's.
            command
                .env_remove("CARGO_ENCODED_RUSTFLAGS")
                .env_remove("RUSTFLAGS");
            let messages = messages(&mut command).expect("cargo builds the crate that asks");
            #[cfg(windows)]
            assert_eq!(is_runtime_static(&messages), text.contains("+crt-static"));
            told(&messages, TOLD_FLAGS).expect("cargo builds for one target")
        };
        let build = "[build]\nrustflags = [\"--cfg\", \"from_build\"]\n";
        assert!(flags(build).contains("--cfg\u{1f}from_build"));
        let target = flags(&format!(
            "{build}[target.'cfg(all())']\nrustflags = [\"--cfg=from_target=\\\"a b\\\"\"]\n"
        ));
        assert!(target.contains("--cfg=from_target=\"a b\""), "{target}");
        assert!(!target.contains("from_build"), "{target}");
        #[cfg(windows)]
        flags("[target.'cfg(windows)']\nrustflags = [\"-Ctarget-feature=+crt-static\"]\n");
    }

    #[test]
    fn the_flags_of_several_targets_are_known_where_they_are_the_same() {
        let build = |flags: &str| json!({ "reason": "build-script-executed", "env": [["PLUGFRAME_RUSTFLAGS", flags]] });
        let other = json!({ "reason": "build-finished", "success": true });
        assert_eq!(
            told(&[build("-Ca"), build("-Ca"), other], TOLD_FLAGS).as_deref(),
            Some("-Ca")
        );
        assert_eq!(told(&[build("-Ca"), build("")], TOLD_FLAGS), None);
    }

    #[test]
    fn the_package_s_features_are_named_with_it() {
        assert_eq!(
            member_features("plugin", "au, extra,plugframe/serde"),
            "plugin/au,plugin/extra,plugframe/serde"
        );
    }

    #[test]
    fn a_shell_is_built_with_the_workspace_s_configuration() {
        let workspace = tempfile::tempdir().expect("the test's temporary folder can be written");
        let shell = workspace.path().join("shell");
        write_package(
            &shell,
            "[package]\nname = \"shell\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
             [lib]\ncrate-type = [\"cdylib\"]\n\n[workspace]\n",
        );
        let configuration = workspace.path().join(".cargo");
        fs::create_dir(&configuration)
            .and_then(|()| {
                fs::write(
                    configuration.join("config.toml"),
                    "[env]\nPLUGFRAME_TEST_WORKSPACE = \"1\"\n",
                )
            })
            .and_then(|()| {
                fs::write(
                    shell.join("src/lib.rs"),
                    "const _: &str = env!(\"PLUGFRAME_TEST_WORKSPACE\");\n",
                )
            })
            .expect("the test's temporary folder can be written");
        let mut command = shell_build(
            workspace.path(),
            &shell.join("Cargo.toml"),
            &workspace.path().join("target"),
        );
        // Without the flags the tests are built with, as a sanitizer's, with which the shell does not build.
        command.env("CARGO_ENCODED_RUSTFLAGS", "");
        let built = artifact(
            &mut command,
            "shell",
            &format!("{DLL_PREFIX}shell{DLL_SUFFIX}"),
        );
        assert!(built.is_ok_and(|library| library.exists()));
    }

    #[test]
    fn a_path_is_quoted_as_toml_reads_it_back() {
        assert_eq!(
            toml_string(r#"--remap-path-prefix=C:\a "b"=."#),
            r#""--remap-path-prefix=C:\\a \"b\"=.""#
        );
    }
}
