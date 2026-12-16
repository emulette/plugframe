//! `cargo plugframe`: builds a plugin package's bundles and runs the format validators on them.
//!
//! - `bundle [--release] [-p <package>]`: the package's library, wrapped as `target/bundles/<name>.vst3` and
//!   `<name>.clap`, and on macOS signed ad hoc for loading on this machine. `<name>` and the bundle identifier come
//!   from the package's `[package.metadata.plugframe]` (`name`, `bundle-id`); `formats` (`["vst3", "clap"]` when it
//!   names none) chooses the bundles, `copyright` is the one the macOS bundles show, and `resources` names files, from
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
//! `--features` and `--locked` reach the package's build as cargo takes them. Without `-p`, the package is the
//! workspace's one plugin package. Signing for distribution and notarization are the
//! distributor's; cargo-plugframe signs ad hoc only.

mod aax;
#[cfg(target_os = "macos")]
mod au;
mod bundle;
mod cargo;
mod clap_validator;
mod command;
mod errors;
mod glue;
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
            let _ = writeln!(io::stderr(), "error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let arguments = parse(env::args().skip(1).collect())?;
    let package = package::find(arguments.package.as_deref())?;
    match arguments.command.as_str() {
        "bundle" => {
            let formats = bundle::formats(&package)?;
            let library = cargo::build_library(&package, &arguments.build)?;
            for format in formats {
                bundle::write(&package, format, &library)?;
            }
        }
        #[cfg(target_os = "macos")]
        "au" => au::build(&package, &arguments.build)?,
        #[cfg(target_os = "macos")]
        "validate-au" if !arguments.build.release => au::validate(&package)?,
        "aax" => aax::build(&package, &arguments.build, arguments.aax_sdk.as_deref())?,
        "validate" if !arguments.build.release => {
            for format in bundle::formats(&package)? {
                let path = bundle::path(&package, format);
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

/// The arguments after the program's name; cargo passes `plugframe` first when run as `cargo plugframe`. Any argument
/// not known, or `--aax-sdk` for a command other than `aax`, is refused, not ignored: `--relase` would build for debug.
fn parse(arguments: Vec<String>) -> Result<Arguments, String> {
    let mut rest = arguments.into_iter().peekable();
    if rest.peek().is_some_and(|first| first == "plugframe") {
        rest.next();
    }
    let command = rest.next().ok_or(errors::USAGE)?;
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
            "-F" | "--features" => parsed.build.features = Some(rest.next().ok_or(errors::USAGE)?),
            "-p" | "--package" => parsed.package = Some(rest.next().ok_or(errors::USAGE)?),
            "--aax-sdk" => parsed.aax_sdk = Some(PathBuf::from(rest.next().ok_or(errors::USAGE)?)),
            _ => return Err(errors::USAGE.to_owned()),
        }
    }
    if parsed.aax_sdk.is_some() && parsed.command != "aax" {
        return Err(errors::USAGE.to_owned());
    }
    Ok(parsed)
}
