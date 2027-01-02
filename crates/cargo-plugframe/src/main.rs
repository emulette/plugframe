//! `cargo plugframe`: builds a plugin package's bundles and runs the format validators on them.
//!
//! The commands, their options and the manifest's keys are in the crate's README.

#![warn(clippy::unwrap_used)]

mod aax;
#[cfg(not(target_os = "linux"))]
mod aax_validator;
#[cfg(target_os = "macos")]
mod au;
mod bundle;
mod cargo;
mod clap_validator;
mod command;
mod describe;
mod doctor;
mod errors;
mod fetched;
mod glue;
mod hot_reload;
mod library;
mod module_info;
mod package;
mod pluginval;
mod presets;
#[cfg(windows)]
mod version_info;
mod vst3_validator;

use std::env;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use bundle::Format;
use errors::{Error, ValidationError};

const USAGE: &str = "usage: cargo plugframe <bundle | presets | au | aax [--aax-sdk <folder>]> [-p <package>] [--release] [--features <features>] [--locked] [--hot-reload], or cargo plugframe <validate | validate-au | validate-aax [--aax-validator <program>] | doctor [--aax-sdk <folder>]> [-p <package>]";

/// What the arguments ask for.
struct Arguments {
    command: String,
    build: cargo::Build,
    package: Option<String>,
    aax_sdk: Option<PathBuf>,
    aax_validator: Option<PathBuf>,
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

/// Says `text` beside the command's output: something the user is to know of, though the command goes on.
fn note(text: &str) {
    // The work goes on without the note where it cannot be written.
    #[expect(
        clippy::disallowed_methods,
        reason = "the command says there what it leaves out"
    )]
    let _ = writeln!(io::stderr(), "note: {text}");
}

fn run() -> Result<(), Error> {
    let Some(arguments) = parse(env::args_os().skip(1).collect())? else {
        // A failure to write the usage leaves nothing else to report it.
        #[expect(
            clippy::disallowed_methods,
            reason = "the usage is the command's output"
        )]
        let _ = writeln!(io::stdout(), "{USAGE}");
        return Ok(());
    };
    let package = package::find(arguments.package.as_deref())?;
    match arguments.command.as_str() {
        "bundle" => {
            let formats = bundle::formats_made(&package)?;
            module_info::check_snapshots(&package)?;
            let mut library = cargo::build_library(&package, &arguments.build)?;
            let mut module = None;
            if arguments.build.hot_reload {
                library = hot_reload::build_shell(&package, &arguments.build, &formats, &library)?;
            } else if formats.iter().any(|format| matches!(format, Format::Vst3)) {
                module = bundle::module(&library)?;
            }
            #[cfg(windows)]
            bundle::keep_symbols(
                &package,
                &arguments.build,
                "bundle",
                &library.with_extension("pdb"),
            )?;
            for format in formats {
                bundle::write(
                    &package,
                    &arguments.build,
                    format,
                    &library,
                    module.as_ref(),
                )?;
            }
        }
        "presets" => presets::write(&package, &arguments.build)?,
        #[cfg(target_os = "macos")]
        "au" => au::build(&package, &arguments.build)?,
        #[cfg(target_os = "macos")]
        "validate-au" => au::validate(&package)?,
        "aax" => aax::build(&package, &arguments.build, arguments.aax_sdk.as_deref())?,
        "validate" => {
            for format in bundle::formats_made(&package)? {
                let path = bundle::path(&package, format);
                if !path.exists() {
                    return Err(ValidationError::BundleNotBuilt.into());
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
        #[cfg(not(target_os = "linux"))]
        "validate-aax" => aax_validator::validate(
            &package,
            arguments.aax_validator.as_deref(),
            env::var_os(doctor::AAX_VALIDATOR_VARIABLE),
        )?,
        "doctor" => doctor::run(&package, arguments.aax_sdk.as_deref())?,
        _ => return Err(Error::Arguments),
    }
    Ok(())
}

/// The commands this system runs.
#[cfg(target_os = "macos")]
const COMMANDS: &[&str] = &[
    "bundle",
    "presets",
    "au",
    "aax",
    "validate",
    "validate-au",
    "validate-aax",
    "doctor",
];
#[cfg(windows)]
const COMMANDS: &[&str] = &[
    "bundle",
    "presets",
    "aax",
    "validate",
    "validate-aax",
    "doctor",
];
#[cfg(target_os = "linux")]
const COMMANDS: &[&str] = &["bundle", "presets", "aax", "validate", "doctor"];
/// The commands that build nothing, which the build's flags would not reach.
const BUILD_NOTHING: [&str; 4] = ["validate", "validate-au", "validate-aax", "doctor"];

/// The arguments after the program's name; cargo passes `plugframe` first when run as `cargo plugframe`. `None` for
/// `--help` or `-h`, which asks for the usage. A command not known, any argument not known, `--aax-sdk` for a command
/// other than `aax` and `doctor`, `--aax-validator` for one other than `validate-aax`, or a build's flag for a command that builds
/// nothing, is refused, not ignored: `--relase` would build for debug. So is one that is no Unicode, but for a path. The
/// command is checked before the package is looked for, so that its error is the usage.
fn parse(arguments: Vec<OsString>) -> Result<Option<Arguments>, Error> {
    let text = |argument: Option<OsString>| {
        argument
            .and_then(|argument| argument.into_string().ok())
            .ok_or(Error::Arguments)
    };
    let mut rest = arguments.into_iter().peekable();
    if rest.peek().is_some_and(|first| first == "plugframe") {
        rest.next();
    }
    let command = text(rest.next())?;
    if command == "--help" || command == "-h" {
        return Ok(None);
    }
    if !COMMANDS.contains(&command.as_str()) {
        return Err(Error::Arguments);
    }
    let mut parsed = Arguments {
        command,
        build: cargo::Build::default(),
        package: None,
        aax_sdk: None,
        aax_validator: None,
    };
    while let Some(argument) = rest.next() {
        match text(Some(argument))?.as_str() {
            "--release" => parsed.build.release = true,
            "--locked" => parsed.build.locked = true,
            "--hot-reload" => parsed.build.hot_reload = true,
            "-F" | "--features" => parsed.build.features = Some(text(rest.next())?),
            "-p" | "--package" => parsed.package = Some(text(rest.next())?),
            "--aax-sdk" => {
                parsed.aax_sdk = Some(PathBuf::from(rest.next().ok_or(Error::Arguments)?))
            }
            "--aax-validator" => {
                parsed.aax_validator = Some(PathBuf::from(rest.next().ok_or(Error::Arguments)?))
            }
            _ => return Err(Error::Arguments),
        }
    }
    let builds = !BUILD_NOTHING.contains(&parsed.command.as_str());
    let build = &parsed.build;
    if (parsed.aax_sdk.is_some() && !matches!(parsed.command.as_str(), "aax" | "doctor"))
        || (parsed.aax_validator.is_some() && parsed.command != "validate-aax")
        || (!builds
            && (build.release || build.locked || build.features.is_some() || build.hot_reload))
        // No shell is made, whose library would change under the presets.
        || (build.hot_reload && parsed.command == "presets")
    {
        return Err(Error::Arguments);
    }
    if build.hot_reload && cfg!(target_os = "linux") {
        return Err(Error::HotReloadOnLinux);
    }
    Ok(Some(parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(arguments: &[&str]) -> Result<Option<Arguments>, Error> {
        parse(arguments.iter().map(OsString::from).collect())
    }

    #[test]
    fn help_asks_for_the_usage_and_an_unknown_command_is_refused_before_the_package_is_looked_for()
    {
        assert!(matches!(parsed(&["plugframe", "--help"]), Ok(None)));
        assert!(matches!(parsed(&["-h"]), Ok(None)));
        assert!(matches!(
            parsed(&["plugframe", "bundel"]),
            Err(Error::Arguments)
        ));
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
            for command in ["validate", "doctor"] {
                let arguments: Vec<&str> = [command].iter().chain(flags).copied().collect();
                assert!(
                    matches!(parsed(&arguments), Err(Error::Arguments)),
                    "{command} {flags:?}"
                );
            }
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
    fn the_presets_are_of_a_build_that_is_no_shell() {
        assert!(matches!(
            parsed(&["presets", "--release", "-p", "x"]),
            Ok(Some(_))
        ));
        assert!(matches!(
            parsed(&["presets", "--hot-reload"]),
            Err(Error::Arguments)
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_refuses_a_hot_reload_shell() {
        assert!(matches!(
            parsed(&["bundle", "--hot-reload"]),
            Err(Error::HotReloadOnLinux)
        ));
    }

    #[test]
    fn only_aax_and_doctor_take_the_sdk_s_folder() {
        for command in ["aax", "doctor"] {
            assert!(
                matches!(parsed(&[command, "--aax-sdk", "sdk"]), Ok(Some(_))),
                "{command}"
            );
        }
        assert!(matches!(
            parsed(&["bundle", "--aax-sdk", "sdk"]),
            Err(Error::Arguments)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn an_argument_that_is_no_unicode_is_a_path_or_refused() {
        use std::os::unix::ffi::OsStringExt;

        let named = |flag: &str| {
            let name = OsString::from_vec(b"sdk\xff".to_vec());
            parse(vec!["doctor".into(), flag.into(), name.clone()]).map(|parsed| (parsed, name))
        };
        let Ok((Some(doctor), name)) = named("--aax-sdk") else {
            panic!("the SDK's folder is a path");
        };
        assert_eq!(doctor.aax_sdk, Some(PathBuf::from(name)));
        assert!(matches!(named("-p"), Err(Error::Arguments)));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn only_validate_aax_takes_the_validator_s_program() {
        let Ok(Some(named)) = parsed(&["validate-aax", "--aax-validator", "check", "-p", "x"])
        else {
            panic!("validate-aax takes the program");
        };
        assert_eq!(named.aax_validator, Some(PathBuf::from("check")));
        assert!(matches!(
            parsed(&["validate", "--aax-validator", "check"]),
            Err(Error::Arguments)
        ));
    }

    #[test]
    fn doctor_takes_the_package() {
        let Ok(Some(doctor)) = parsed(&["doctor", "-p", "x"]) else {
            panic!("doctor takes the package");
        };
        assert_eq!(doctor.package.as_deref(), Some("x"));
    }
}
