//! `cargo plugframe doctor`: which of the tools that the commands run for a package's formats this machine has.
//!
//! `TOOLS` is the one list of them. cargo itself is there, as it runs the command, and what macOS and Windows bring, as
//! `codesign` and `ditto`, is not listed.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::aax;
use crate::bundle::{self, Format};
use crate::errors::{Error, ManifestError};
use crate::package::Package;

/// The environment variable that names the program `validate-aax` runs.
pub(crate) const AAX_VALIDATOR_VARIABLE: &str = "AAX_VALIDATOR";

const MACOS: &str = "macos";
const WINDOWS: &str = "windows";
const LINUX: &str = "linux";

/// What of a package a command needs a tool for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// Whatever the package makes.
    Any,
    Vst3,
    Clap,
    Au,
    Aax,
}

/// How a tool is looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// One of these programs lies along `PATH`; none is run.
    Program(&'static [&'static str]),
    /// macOS' command line tools: `git` and `strip` lie along `PATH` without them, and fail.
    CommandLineTools,
    /// Xcode itself, which the command line tools' `xcodebuild` fails without.
    Xcode,
    /// The C++ tools of any Visual Studio, by its installer's `vswhere`.
    VisualStudio,
    AaxSdk,
    AaxValidator,
}

/// A tool the commands run.
struct Tool {
    name: &'static str,
    /// `std::env::consts::OS` of the systems it is needed on.
    systems: &'static [&'static str],
    /// The parts of a package it is needed for, each with what for.
    uses: &'static [(Part, &'static str)],
    look: Look,
    /// How to get it, in a few words.
    get: &'static str,
    /// The package builds without it: its absence is told with what does not run then, and is no failure.
    optional: bool,
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "Xcode's command line tools",
        systems: &[MACOS],
        uses: &[(Part::Any, "every build")],
        look: Look::CommandLineTools,
        get: "run xcode-select --install",
        optional: false,
    },
    Tool {
        name: "Xcode",
        systems: &[MACOS],
        uses: &[(Part::Vst3, "validate's first run")],
        look: Look::Xcode,
        get: "install it from the App Store, open it once, and select it with sudo xcode-select -s /Applications/Xcode.app",
        optional: true,
    },
    Tool {
        name: "Visual Studio's C++ tools",
        systems: &[WINDOWS],
        uses: &[(Part::Any, "every build")],
        look: Look::VisualStudio,
        get: "install Visual Studio or its Build Tools with the workload Desktop development with C++",
        optional: false,
    },
    Tool {
        name: "the linker cc",
        systems: &[LINUX],
        uses: &[(Part::Any, "every build")],
        look: Look::Program(&["cc"]),
        get: "install gcc or clang with the system's package manager",
        optional: false,
    },
    Tool {
        name: "strip",
        systems: &[LINUX],
        uses: &[
            (Part::Vst3, "bundle --release"),
            (Part::Clap, "bundle --release"),
        ],
        look: Look::Program(&["strip"]),
        get: "install binutils with the system's package manager",
        optional: true,
    },
    Tool {
        name: "a C++ compiler",
        systems: &[LINUX],
        uses: &[(Part::Vst3, "validate's first run")],
        look: Look::Program(&["c++", "g++", "clang++"]),
        get: "install g++ or clang with the system's package manager",
        optional: true,
    },
    Tool {
        name: "CMake",
        systems: &[MACOS, WINDOWS, LINUX],
        uses: &[
            (Part::Au, "au"),
            (Part::Aax, "aax"),
            (Part::Vst3, "validate's first run"),
        ],
        look: Look::Program(&["cmake"]),
        get: "install it from cmake.org or with a package manager",
        optional: true,
    },
    Tool {
        name: "Make",
        systems: &[LINUX],
        uses: &[(Part::Vst3, "validate's first run")],
        look: Look::Program(&["make", "gmake"]),
        get: "install make with the system's package manager",
        optional: true,
    },
    Tool {
        name: "Git",
        systems: &[MACOS, WINDOWS, LINUX],
        uses: &[
            (Part::Vst3, "validate's first run"),
            (Part::Clap, "validate's first run"),
        ],
        look: Look::Program(&["git"]),
        get: "install it from git-scm.com or with a package manager",
        optional: true,
    },
    Tool {
        name: "curl",
        systems: &[MACOS, WINDOWS, LINUX],
        uses: &[
            (Part::Vst3, "validate's first run"),
            (Part::Au, "validate-au's first run"),
        ],
        look: Look::Program(&["curl"]),
        get: "install it with a package manager",
        optional: true,
    },
    Tool {
        name: "unzip",
        systems: &[LINUX],
        uses: &[(Part::Vst3, "validate's first run")],
        look: Look::Program(&["unzip"]),
        get: "install it with the system's package manager",
        optional: true,
    },
    Tool {
        name: "auval",
        systems: &[MACOS],
        uses: &[(Part::Au, "validate-au")],
        look: Look::Program(&["auval"]),
        get: "macOS has it in /usr/bin: put that folder on PATH",
        optional: true,
    },
    Tool {
        name: "the AAX SDK",
        systems: &[MACOS, WINDOWS],
        uses: &[(Part::Aax, "aax")],
        look: Look::AaxSdk,
        get: "download it from Avid's developer site and name its folder with --aax-sdk or in AAX_SDK_DIR",
        optional: true,
    },
    Tool {
        name: "an AAX validator",
        systems: &[MACOS, WINDOWS],
        uses: &[(Part::Aax, "validate-aax")],
        look: Look::AaxValidator,
        get: "Avid gives its own to its developers: name your command around it in AAX_VALIDATOR",
        optional: true,
    },
];

/// A tool a package needs, and whether the machine has it.
struct Found {
    tool: &'static Tool,
    /// What the package needs it for.
    uses: Vec<&'static str>,
    there: bool,
}

/// The tools `parts` of a package need on `system`, each looked for with `there`.
fn look(system: &str, parts: &[Part], there: &dyn Fn(Look) -> bool) -> Vec<Found> {
    TOOLS
        .iter()
        .filter(|tool| tool.systems.contains(&system))
        .filter_map(|tool| {
            let mut uses: Vec<&'static str> = Vec::new();
            for (part, what) in tool.uses {
                if (*part == Part::Any || parts.contains(part)) && !uses.contains(what) {
                    uses.push(what);
                }
            }
            (!uses.is_empty()).then(|| Found {
                tool,
                uses,
                there: there(tool.look),
            })
        })
        .collect()
}

/// The parts of `package` that `system` builds.
fn parts(package: &Package, system: &str) -> Result<Vec<Part>, ManifestError> {
    let mut parts: Vec<Part> = bundle::formats(package)?
        .into_iter()
        .map(|format| match format {
            Format::Vst3 => Part::Vst3,
            Format::Clap => Part::Clap,
        })
        .collect();
    if package.au.is_some() && system == MACOS {
        parts.push(Part::Au);
    }
    if package.aax.is_some() && system != LINUX {
        parts.push(Part::Aax);
    }
    Ok(parts)
}

/// Prints each tool `package` needs here, what for, whether it is there and how to get it where it is not; an error
/// where one that every build needs is missing. The AAX SDK is looked for in `aax_sdk`, or where `AAX_SDK_DIR` names it.
pub(crate) fn run(package: &Package, aax_sdk: Option<&Path>) -> Result<(), Error> {
    let system = env::consts::OS;
    let found = look(system, &parts(package, system)?, &|look| {
        is_there(look, aax_sdk)
    });
    #[expect(
        clippy::disallowed_methods,
        reason = "what the machine has is the command's output"
    )]
    let mut out = io::stdout();
    for line in found.iter().map(line) {
        writeln!(out, "{line}").map_err(Error::NotPrinted)?;
    }
    missing(&found)
}

/// What the command prints of a tool.
fn line(found: &Found) -> String {
    let (name, uses) = (found.tool.name, found.uses.join(", "));
    let get = found.tool.get;
    match (found.there, found.tool.optional) {
        (true, _) => format!("found: {name}, for {uses}"),
        (false, false) => format!("missing: {name}, for {uses}: {get}"),
        (false, true) => format!("not there: {name}, needed for {uses} alone: {get}"),
    }
}

/// An error naming the tools of `found` that are missing and not optional.
fn missing(found: &[Found]) -> Result<(), Error> {
    let missing: Vec<&'static str> = found
        .iter()
        .filter(|found| !found.there && !found.tool.optional)
        .map(|found| found.tool.name)
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Error::ToolsMissing(missing))
    }
}

/// Whether this machine has what `look` looks for, the AAX SDK in `aax_sdk` where it is given.
fn is_there(look: Look, aax_sdk: Option<&Path>) -> bool {
    let path = env::var_os("PATH").unwrap_or_default();
    match look {
        Look::Program(names) => names.iter().any(|name| is_program(Path::new(name), &path)),
        Look::CommandLineTools => runs(Command::new("xcode-select").arg("-p")).is_some(),
        Look::Xcode => runs(Command::new("xcodebuild").arg("-version")).is_some(),
        Look::VisualStudio => {
            // The installer puts it there whatever folder Visual Studio is in.
            let vswhere = env::var_os("ProgramFiles(x86)").map(|folder| {
                PathBuf::from(folder).join(r"Microsoft Visual Studio\Installer\vswhere.exe")
            });
            // It succeeds without a word where no Visual Studio has the tools.
            vswhere
                .and_then(|vswhere| {
                    runs(Command::new(vswhere).args([
                        "-latest",
                        "-products",
                        "*",
                        "-requires",
                        "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                        "-property",
                        "installationPath",
                    ]))
                })
                .is_some_and(|said| !said.trim_ascii().is_empty())
        }
        Look::AaxSdk => aax::sdk_folder(aax_sdk).is_some_and(|sdk| aax::is_sdk(&sdk)),
        Look::AaxValidator => env::var_os(AAX_VALIDATOR_VARIABLE)
            .is_some_and(|program| is_program(Path::new(&program), &path)),
    }
}

/// What `command` says on its standard output, where it runs and succeeds.
fn runs(command: &mut Command) -> Option<Vec<u8>> {
    let output = command.output().ok()?;
    output.status.success().then_some(output.stdout)
}

/// Whether `program` is a file that runs: the one at the path it is, or, for a name alone, one in a folder of `path`,
/// as the system looks for it.
fn is_program(program: &Path, path: &OsStr) -> bool {
    if program.components().count() != 1 {
        return is_executable(program);
    }
    env::split_paths(path).any(|folder| {
        let program = folder.join(program);
        is_executable(&program) || (cfg!(windows) && is_executable(&program.with_extension("exe")))
    })
}

fn is_executable(program: &Path) -> bool {
    fs::metadata(program).is_ok_and(|file| {
        #[cfg(unix)]
        let runs = {
            use std::os::unix::fs::PermissionsExt;
            file.permissions().mode() & 0o111 != 0
        };
        #[cfg(not(unix))]
        let runs = true;
        file.is_file() && runs
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of the tools `parts` need on `system`.
    fn needed(system: &str, parts: &[Part]) -> Vec<&'static str> {
        look(system, parts, &|_| true)
            .iter()
            .map(|found| found.tool.name)
            .collect()
    }

    #[test]
    fn a_package_needs_the_tools_of_its_formats_on_the_system() {
        assert_eq!(
            needed(MACOS, &[Part::Clap]),
            ["Xcode's command line tools", "Git"]
        );
        assert_eq!(
            needed(MACOS, &[Part::Vst3, Part::Clap]),
            [
                "Xcode's command line tools",
                "Xcode",
                "CMake",
                "Git",
                "curl"
            ]
        );
        assert_eq!(
            needed(MACOS, &[Part::Clap, Part::Au]),
            [
                "Xcode's command line tools",
                "CMake",
                "Git",
                "curl",
                "auval"
            ]
        );
        assert_eq!(
            needed(WINDOWS, &[Part::Clap, Part::Aax]),
            [
                "Visual Studio's C++ tools",
                "CMake",
                "Git",
                "the AAX SDK",
                "an AAX validator"
            ]
        );
        assert_eq!(
            needed(LINUX, &[Part::Vst3]),
            [
                "the linker cc",
                "strip",
                "a C++ compiler",
                "CMake",
                "Make",
                "Git",
                "curl",
                "unzip"
            ]
        );
        assert_eq!(
            needed(LINUX, &[Part::Clap]),
            ["the linker cc", "strip", "Git"]
        );
    }

    #[test]
    fn a_tool_says_what_the_package_needs_it_for_alone() {
        let found = look(MACOS, &[Part::Vst3, Part::Aax], &|_| true);
        let cmake = found
            .iter()
            .find(|found| found.tool.name == "CMake")
            .expect("both need it");
        assert_eq!(cmake.uses, ["aax", "validate's first run"]);
    }

    #[test]
    fn a_missing_tool_is_a_failure_unless_it_is_optional() {
        let every = [Part::Vst3, Part::Clap, Part::Au, Part::Aax];
        for (system, name) in [
            (MACOS, "Xcode's command line tools"),
            (WINDOWS, "Visual Studio's C++ tools"),
            (LINUX, "the linker cc"),
        ] {
            let compiler = TOOLS
                .iter()
                .find(|tool| tool.name == name)
                .expect("the tools list the compiler")
                .look;
            let with = |there: &dyn Fn(Look) -> bool| super::missing(&look(system, &every, there));
            assert!(with(&|look| look != Look::AaxSdk).is_ok(), "{system}");
            assert!(with(&|look| look == compiler).is_ok(), "{system}");
            assert!(
                matches!(
                    with(&|look| look != compiler),
                    Err(Error::ToolsMissing(missing)) if missing == [name]
                ),
                "{system}"
            );
        }
    }

    #[test]
    fn the_aax_sdk_is_looked_for_in_the_folder_given() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let there = || is_there(Look::AaxSdk, Some(folder.path()));
        assert!(!there());
        let cmake = folder.path().join("cmake");
        fs::create_dir(&cmake).expect("the test's temporary folder can be written");
        fs::write(cmake.join("AAX_SDKFunctions.cmake"), "")
            .expect("the test's temporary folder can be written");
        assert!(there());
    }

    #[test]
    fn a_program_is_found_along_the_path_or_where_it_is_named() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let program = folder
            .path()
            .join(format!("tool{}", env::consts::EXE_SUFFIX));
        fs::write(&program, "").expect("the test's temporary folder can be written");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(!is_program(Path::new("tool"), folder.path().as_os_str()));
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
                .expect("the test's file can be made executable");
        }
        let path = folder.path().as_os_str();
        assert!(is_program(Path::new("tool"), path));
        assert!(!is_program(Path::new("another"), path));
        assert!(!is_program(Path::new("tool"), OsStr::new("")));
        assert!(is_program(&program, OsStr::new("")));
    }
}
