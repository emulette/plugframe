//! Cargo, run from the workspace root.

use std::env;
use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::errors::{BuildError, MetadataError, StepError};
use crate::package::Package;

/// What the build of a VST3 or CLAP bundle sets, which plugframe-glue's build script reads to leave its C ABI out.
const BUNDLE: &str = "PLUGFRAME_BUNDLE";

/// What has rustc write the paths `remaps` names in place of the folders' only where the code names them.
const MACRO_SCOPE: &str = "--remap-path-scope=macro";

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
/// are of the workspace and of cargo's home folder no more (`remaps`): in a release build all of them, in a
/// development build those its code names, as a panic's location, its debug information left for a debugger to find
/// the sources by; for a hot reload shell, which is never given out, as `cargo build` writes them. Cargo's diagnostics
/// go to the terminal as they come.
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
        with_remaps(&mut command, package, build);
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
    command.stderr(Stdio::inherit());
    let output = command
        .output()
        .map_err(|error| BuildError::Cargo(error.into()))?;
    if !output.status.success() {
        return Err(BuildError::Cargo(StepError::Status(output.status)));
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| {
            message["reason"] == "compiler-artifact" && message["target"]["name"] == target
        })
        .filter_map(|message| message["filenames"].as_array().cloned())
        .flatten()
        .filter_map(|file| file.as_str().map(PathBuf::from))
        .find(|file| file.file_name().is_some_and(|file_name| file_name == name))
        .ok_or_else(|| BuildError::NoLibrary(name.to_owned()))
}

/// Gives the build `command` the flags that write the paths of the sources as `built` says.
fn with_remaps(command: &mut Command, package: &Package, build: &Build) {
    let mut flags = remaps(&package.workspace_root, cargo_home().as_deref());
    // rustc takes the scope once: the user's, where the user gives one.
    let scoped = [
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTFLAGS",
        "CARGO_BUILD_RUSTFLAGS",
    ]
    .iter()
    .filter_map(env::var_os)
    .any(|flags| flags.to_string_lossy().contains("--remap-path-scope"));
    if !build.release && !scoped {
        flags.push(MACRO_SCOPE.to_owned());
    }
    match with_rustflags(
        env::var_os("CARGO_ENCODED_RUSTFLAGS"),
        env::var_os("RUSTFLAGS"),
        env::var_os("CARGO_BUILD_RUSTFLAGS"),
        &flags,
    ) {
        Rustflags::Encoded(encoded) => {
            command.env("CARGO_ENCODED_RUSTFLAGS", encoded);
        }
        Rustflags::Build(flags) => {
            command.env("CARGO_BUILD_RUSTFLAGS", flags);
        }
        Rustflags::Config(config) => {
            command.args(["--config", &config]);
        }
    }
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

/// The flags that write the paths of the sources in cargo's home folder from `cargo` on, and those in the workspace
/// from `.` on, in place of the folders on the machine that builds: the latter last, which rustc takes where both
/// match.
fn remaps(workspace: &Path, cargo_home: Option<&Path>) -> Vec<String> {
    cargo_home
        .map(|home| (home, "cargo"))
        .into_iter()
        .chain([(workspace, ".")])
        .map(|(from, to)| format!("--remap-path-prefix={}={to}", from.to_string_lossy()))
        .collect()
}

/// How the build is given flags of rustc's besides those the user gives.
#[derive(Debug, PartialEq)]
enum Rustflags {
    /// `CARGO_ENCODED_RUSTFLAGS` as it is to be: the others, then the user's flags of it or of `RUSTFLAGS`, either of
    /// which takes the place of every flag the configuration gives. The user's come last, so that rustc takes a remap
    /// of the user's over the others where both match.
    Encoded(OsString),
    /// `CARGO_BUILD_RUSTFLAGS` as it is to be: the user's, then the others, split at spaces, which cargo puts after
    /// the configuration's `build.rustflags`, whether it gives them as an array or as a string.
    Build(OsString),
    /// A `--config` that gives the others as `build.rustflags`, for flags with spaces in them: cargo puts them after
    /// those of the configuration, and refuses a configuration that gives `build.rustflags` as a string.
    Config(String),
}

/// How the build is given `flags` beside the user's `CARGO_ENCODED_RUSTFLAGS`, `RUSTFLAGS` and
/// `CARGO_BUILD_RUSTFLAGS`, of which cargo reads the first it is given. A configuration that sets
/// `target.<triple>.rustflags` takes the place of `build.rustflags`, and of the latter two's flags.
fn with_rustflags(
    encoded: Option<OsString>,
    plain: Option<OsString>,
    build: Option<OsString>,
    flags: &[String],
) -> Rustflags {
    let given = match (encoded, plain) {
        (Some(encoded), _) => encoded,
        (None, Some(plain)) => {
            let plain = plain.to_string_lossy().into_owned();
            plain
                .split(' ')
                .filter(|flag| !flag.is_empty())
                .collect::<Vec<_>>()
                .join(ENCODED_SEPARATOR)
                .into()
        }
        (None, None) if flags.iter().any(|flag| flag.contains(char::is_whitespace)) => {
            let quoted: Vec<String> = flags.iter().map(|flag| toml_string(flag)).collect();
            return Rustflags::Config(format!("build.rustflags=[{}]", quoted.join(", ")));
        }
        (None, None) => {
            let mut all = build.unwrap_or_default();
            for flag in flags {
                if !all.is_empty() {
                    all.push(" ");
                }
                all.push(flag);
            }
            return Rustflags::Build(all);
        }
    };
    let mut all = OsString::from(flags.join(ENCODED_SEPARATOR));
    if !given.is_empty() {
        if !all.is_empty() {
            all.push(ENCODED_SEPARATOR);
        }
        all.push(given);
    }
    Rustflags::Encoded(all)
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
    use std::fs;

    use super::*;
    use crate::glue::tests::write_package;

    const FLAGS: [&str; 2] = ["--remap-path-prefix=/h=cargo", "--remap-path-prefix=/w=."];

    fn flags() -> Vec<String> {
        FLAGS.map(str::to_owned).to_vec()
    }

    #[test]
    fn the_sources_paths_are_written_from_cargo_and_the_workspace_on() {
        assert_eq!(
            remaps(Path::new("/w"), Some(Path::new("/h"))),
            flags(),
            "the workspace's last, which rustc takes where both match"
        );
        assert_eq!(remaps(Path::new("/w"), None), ["--remap-path-prefix=/w=."]);
    }

    #[test]
    fn the_flags_go_where_cargo_reads_them_before_the_user_s_remaps() {
        assert_eq!(
            with_rustflags(None, None, None, &flags()),
            Rustflags::Build(FLAGS.join(" ").into())
        );
        assert_eq!(
            with_rustflags(None, None, Some("-Cdebuginfo=1".into()), &flags()),
            Rustflags::Build(format!("-Cdebuginfo=1 {}", FLAGS.join(" ")).into()),
            "the user's CARGO_BUILD_RUSTFLAGS kept"
        );
        assert_eq!(
            with_rustflags(None, None, None, &["--remap-path-prefix=/a b=.".to_owned()]),
            Rustflags::Config(r#"build.rustflags=["--remap-path-prefix=/a b=."]"#.to_owned()),
            "a flag with a space, which CARGO_BUILD_RUSTFLAGS would split"
        );
        let encoded = |flags: &[&str]| Rustflags::Encoded(flags.join("\u{1f}").into());
        assert_eq!(
            with_rustflags(None, Some(" -C  target-cpu=native ".into()), None, &flags()),
            encoded(&[FLAGS[0], FLAGS[1], "-C", "target-cpu=native"])
        );
        assert_eq!(
            with_rustflags(
                Some("-Cdebuginfo=1\u{1f}-C\u{1f}a b".into()),
                Some("-Cignored".into()),
                None,
                &flags()
            ),
            encoded(&[FLAGS[0], FLAGS[1], "-Cdebuginfo=1", "-C", "a b"]),
            "the encoded flags are cargo's, the plain ones not"
        );
        assert_eq!(
            with_rustflags(Some("".into()), None, None, &flags()),
            encoded(&FLAGS)
        );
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
