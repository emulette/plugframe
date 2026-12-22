//! `cargo plugframe`: builds a plugin package's bundles and runs the format validators on them.
//!
//! - `bundle [--release] [-p <package>]`: the package's library, wrapped as `target/bundles/<name>.vst3` and
//!   `<name>.clap`, and on macOS signed ad hoc for loading on this machine. `<name>` and the bundle identifier come
//!   from the package's `[package.metadata.plugframe]` (`name`, `bundle-id`); `formats` (`["vst3", "clap"]` when it
//!   names none) chooses the bundles, `copyright` is the one the macOS bundles show (and the AAX on both systems, its
//!   vendor where there is none), and `resources` names files, from
//!   the package's folder, that every bundle carries in `Contents/Resources` (the Windows CLAP file carries none).
//! - `validate [-p <package>]`: Steinberg's VST3 validator and clap-validator on the bundles `formats` chooses, each
//!   built from its source at a fixed commit the first time, and Tracktion's pluginval on the VST3, its release
//!   downloaded and checked the first time.
//!
//! - `au [--release] [-p <package>]`, on macOS: the package's library as a static library, linked with plugframe-glue's
//!   C++ into `target/bundles/<name>.component`, signed ad hoc. The AU's codes and vendor come from
//!   `[package.metadata.plugframe.au]` (`subtype`, `manufacturer`, `vendor`).
//! - `validate-au [-p <package>]`, on macOS: `auval` and pluginval on a copy of the AU, installed in
//!   `~/Library/Audio/Plug-Ins/Components` as `<name> (validation).component` while they run, where they find it by
//!   its codes. The copy declares the manufacturer `PfVd`, so that a release of the plugin installed with its own codes
//!   is not the one they check.
//!
//! - `aax [--release] [--aax-sdk <folder>] [-p <package>]`: the package's library as a static library, linked with
//!   plugframe-glue's C++ against the developer's AAX SDK (`--aax-sdk`, or `AAX_SDK_DIR`) into
//!   `target/bundles/<name>.aaxplugin`. Its ids, vendor and category come from `[package.metadata.plugframe.aax]`, with
//!   each of the plugin's layouts' insert ids, and their `audiosuite` ids for a processing AudioSuite plugin, in its
//!   `layouts` table, `analysis` for an analysis AudioSuite plugin, which renders too as the plugin's one AudioSuite
//!   plugin, `multi-mono = false` for a plugin Pro Tools is not to offer in multi-mono, `group-pages = true` for a
//!   control surface's pages by the parameters' groups, `disable-handles = true` for a processing AudioSuite plugin
//!   that renders without handles, its clips then ending its tail after the selection, and optional `short-names`,
//!   `effect-id` and `analysis-effect-id`. Check it with Avid's AAX Validator and Pro Tools Developer;
//!   cargo-plugframe does not run them.
//!
//! `au` and `aax` build the plugin as the kind `[package.metadata.plugframe] kind` names: `effect`, where it names
//! none, `midi-controlled-effect`, `instrument` or `midi-effect`, which must be the kind the plugin's buses and MIDI
//! make it, as a bundle of another kind does not load.
//!
//! `--hot-reload` makes the bundle a hot reload shell, for development: its binary loads the package's library where
//! `cargo build` writes it, `target/debug` or with `--release` `target/release`, and as a `cargo build` of the package's
//! library with the same features writes it again, swaps every instance the host has for one of the new build, which
//! takes the old one's state; a build that changes the parameters, buses or what else the host keeps of an instance
//! is not swapped in, and the log says so. The plugin's codes and names are its own, so that a session saved with the
//! shell opens with the plugin. `validate` and `validate-au` refuse a shell.
//!
//! `--features` and `--locked` reach the package's build as cargo takes them; `validate` and `validate-au`, which build
//! nothing, refuse them, as they refuse `--release` and `--hot-reload`. `cargo plugframe --help` prints the usage. Without `-p`, the
//! package is the workspace's one plugin package. Signing for distribution and notarization are the distributor's;
//! cargo-plugframe signs the VST3, CLAP and AU ad hoc on macOS, and the AAX not at all.

#![warn(clippy::unwrap_used)]

mod aax;
#[cfg(target_os = "macos")]
mod au;
mod bundle;
mod cargo;
mod clap_validator;
mod command;
mod errors;
mod glue;
mod hot_reload;
mod package;
mod pluginval;
mod vst3_validator;

use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use bundle::Format;

/// What the arguments ask for.
struct Arguments {
    command: String,
    build: cargo::Build,
    package: Option<String>,
    aax_sdk: Option<PathBuf>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // A failure to write the error leaves the exit code to report it.
            #[expect(
                clippy::disallowed_methods,
                reason = "the command reports its error there"
            )]
            let _ = writeln!(io::stderr(), "error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let Some(arguments) = parse(env::args().skip(1).collect())? else {
        // A failure to write the usage leaves nothing else to report it.
        #[expect(
            clippy::disallowed_methods,
            reason = "the usage is the command's output"
        )]
        let _ = writeln!(io::stdout(), "{}", errors::USAGE);
        return Ok(());
    };
    let package = package::find(arguments.package.as_deref())?;
    match arguments.command.as_str() {
        "bundle" => {
            let formats = bundle::formats(&package)?;
            let mut library = cargo::build_library(&package, &arguments.build)?;
            if arguments.build.hot_reload {
                library = hot_reload::build_shell(&package, &formats, &library)?;
            }
            for format in formats {
                bundle::write(&package, format, &library)?;
            }
        }
        #[cfg(target_os = "macos")]
        "au" => au::build(&package, &arguments.build)?,
        #[cfg(target_os = "macos")]
        "validate-au" => au::validate(&package)?,
        "aax" => aax::build(&package, &arguments.build, arguments.aax_sdk.as_deref())?,
        "validate" => {
            for format in bundle::formats(&package)? {
                let path = bundle::path(&package, format);
                if !path.exists() {
                    return Err(errors::BUNDLE_NOT_BUILT.to_owned());
                }
                hot_reload::refuse_shell(&bundle::binary_file(&package, format))?;
                match format {
                    Format::Vst3 => {
                        vst3_validator::validate(&package, &path)?;
                        pluginval::validate(&package, &path)?;
                    }
                    Format::Clap => clap_validator::validate(&package, &path)?,
                }
            }
        }
        _ => return Err(errors::USAGE.to_owned()),
    }
    Ok(())
}

/// The commands this system runs.
#[cfg(target_os = "macos")]
const COMMANDS: [&str; 5] = ["bundle", "au", "aax", "validate", "validate-au"];
#[cfg(not(target_os = "macos"))]
const COMMANDS: [&str; 3] = ["bundle", "aax", "validate"];
/// The commands that build nothing, which the build's flags would not reach.
const VALIDATIONS: [&str; 2] = ["validate", "validate-au"];

/// The arguments after the program's name; cargo passes `plugframe` first when run as `cargo plugframe`. `None` for
/// `--help` or `-h`, which asks for the usage. A command not known, any argument not known, `--aax-sdk` for a command
/// other than `aax`, or a build's flag for a command that builds nothing, is refused, not ignored: `--relase` would
/// build for debug. The command is checked before the package is looked for, so that its error is the usage.
fn parse(arguments: Vec<String>) -> Result<Option<Arguments>, String> {
    let mut rest = arguments.into_iter().peekable();
    if rest.peek().is_some_and(|first| first == "plugframe") {
        rest.next();
    }
    let command = rest.next().ok_or(errors::USAGE)?;
    if command == "--help" || command == "-h" {
        return Ok(None);
    }
    if !COMMANDS.contains(&command.as_str()) {
        return Err(errors::USAGE.to_owned());
    }
    let mut parsed = Arguments {
        command,
        build: cargo::Build::default(),
        package: None,
        aax_sdk: None,
    };
    while let Some(argument) = rest.next() {
        match argument.as_str() {
            "--release" => parsed.build.release = true,
            "--locked" => parsed.build.locked = true,
            "--hot-reload" => parsed.build.hot_reload = true,
            "-F" | "--features" => parsed.build.features = Some(rest.next().ok_or(errors::USAGE)?),
            "-p" | "--package" => parsed.package = Some(rest.next().ok_or(errors::USAGE)?),
            "--aax-sdk" => parsed.aax_sdk = Some(PathBuf::from(rest.next().ok_or(errors::USAGE)?)),
            _ => return Err(errors::USAGE.to_owned()),
        }
    }
    let builds = !VALIDATIONS.contains(&parsed.command.as_str());
    let build = &parsed.build;
    if (parsed.aax_sdk.is_some() && parsed.command != "aax")
        || (!builds
            && (build.release || build.locked || build.features.is_some() || build.hot_reload))
    {
        return Err(errors::USAGE.to_owned());
    }
    Ok(Some(parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(arguments: &[&str]) -> Result<Option<Arguments>, String> {
        parse(
            arguments
                .iter()
                .map(|&argument| argument.to_owned())
                .collect(),
        )
    }

    #[test]
    fn help_asks_for_the_usage_and_an_unknown_command_is_refused_before_the_package_is_looked_for()
    {
        assert!(matches!(parsed(&["plugframe", "--help"]), Ok(None)));
        assert!(matches!(parsed(&["-h"]), Ok(None)));
        assert_eq!(
            parsed(&["plugframe", "bundel"]).err(),
            Some(errors::USAGE.to_owned())
        );
    }

    #[test]
    fn a_command_that_builds_nothing_refuses_the_build_s_flags() {
        for flags in [
            &["--release"][..],
            &["--locked"],
            &["--features", "x"],
            &["--hot-reload"],
            &["-F", "x"],
        ] {
            let arguments: Vec<&str> = ["validate"].iter().chain(flags).copied().collect();
            assert_eq!(
                parsed(&arguments).err(),
                Some(errors::USAGE.to_owned()),
                "{flags:?}"
            );
        }
        let arguments = ["bundle", "--release", "--locked", "-F", "x", "-p", "y"];
        let Ok(Some(bundle)) = parsed(&arguments) else {
            panic!("bundle takes the build's flags");
        };
        assert!(bundle.build.release && bundle.build.locked);
        assert_eq!(bundle.build.features.as_deref(), Some("x"));
        assert_eq!(bundle.package.as_deref(), Some("y"));
    }

    #[test]
    fn only_aax_takes_the_sdk_s_folder() {
        assert!(matches!(parsed(&["aax", "--aax-sdk", "sdk"]), Ok(Some(_))));
        assert_eq!(
            parsed(&["bundle", "--aax-sdk", "sdk"]).err(),
            Some(errors::USAGE.to_owned())
        );
    }
}
