//! Hot reload shells: development bundles whose binary loads the package's library as `cargo build` writes it, and
//! loads it again as it changes, swapping the plugin's instances for ones of the new build. The shell of the VST3 and
//! CLAP bundles is a crate cargo-plugframe writes in the target folder and builds against the plugframe-vst3 and
//! plugframe-clap the package depends on; the AU's and the AAX's is plugframe-glue's C++, built to load the library.
//! Every shell's binary carries `MARKER`, by which the validating commands refuse it.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::bundle::Format;
use crate::cargo;
use crate::errors::{BuildError, Error, ValidationError};
use crate::package::Package;

/// What every hot reload shell's binary carries: the Rust shells' exported symbol, plugframe-glue's C++ a string of it.
pub(crate) const MARKER: &str = "plugframe_hot_reload_shell";

/// Whether the binary at `path` is a hot reload shell's: whether it carries `MARKER`.
pub(crate) fn is_shell(path: &Path) -> Result<bool, ValidationError> {
    let bytes = fs::read(path).map_err(|error| ValidationError::BinaryUnread {
        binary: path.to_path_buf(),
        error,
    })?;
    Ok(bytes
        .windows(MARKER.len())
        .any(|window| window == MARKER.as_bytes()))
}

/// Refuses the bundle whose binary is at `binary` where it is a hot reload shell, which validates nothing of the build
/// a user is given.
pub(crate) fn refuse_shell(binary: &Path) -> Result<(), ValidationError> {
    if is_shell(binary)? {
        return Err(ValidationError::HotReloadShell(binary.to_path_buf()));
    }
    Ok(())
}

/// The adapter crate of `format`.
fn adapter(format: Format) -> &'static str {
    match format {
        Format::Vst3 => "plugframe-vst3",
        Format::Clap => "plugframe-clap",
    }
}

/// Writes and builds the shell of `formats` that loads `library`, the package's dynamic library, which `build` built;
/// returns the shell's dynamic library.
pub(crate) fn build_shell(
    package: &Package,
    build: &cargo::Build,
    formats: &[Format],
    library: &Path,
) -> Result<PathBuf, Error> {
    let adapters = adapters(package, build, formats)?;
    let folder = package
        .target_directory
        .join("plugframe-hot-reload")
        .join(&package.name);
    let shell_library = format!("{}_hot_reload", package.library);
    let written = || -> std::io::Result<()> {
        fs::create_dir_all(&folder)?;
        fs::write(
            folder.join("Cargo.toml"),
            manifest(&package.name, &shell_library, &adapters),
        )?;
        fs::write(folder.join("lib.rs"), source(package, formats, library))?;
        // The versions the package builds with, where the workspace has a lockfile, so that the shell's are the same.
        let lockfile = package.workspace_root.join("Cargo.lock");
        if lockfile.exists() {
            fs::copy(lockfile, folder.join("Cargo.lock"))?;
        }
        Ok(())
    };
    written().map_err(|error| BuildError::ShellNotWritten {
        folder: folder.clone(),
        error,
    })?;
    let shell = cargo::build_shell(
        &package.workspace_root,
        &folder.join("Cargo.toml"),
        &package.target_directory,
        &shell_library,
    )?;
    Ok(shell)
}

/// The folder of each adapter crate of `formats` the package depends on with the features `build` gives, as cargo
/// resolves it.
fn adapters(
    package: &Package,
    build: &cargo::Build,
    formats: &[Format],
) -> Result<Vec<(&'static str, PathBuf)>, Error> {
    let metadata = cargo::metadata(package, build)?;
    formats
        .iter()
        .map(|&format| {
            let name = adapter(format);
            dependency(&metadata, &package.name, name)
                .map(|folder| (name, folder))
                .ok_or_else(|| BuildError::NoAdapter(name).into())
        })
        .collect()
}

/// The folder of the package named `dependency` that the workspace's package named `package` depends on, in
/// `cargo metadata`'s JSON with its dependencies resolved.
fn dependency(metadata: &Value, package: &str, dependency: &str) -> Option<PathBuf> {
    let packages = metadata["packages"].as_array()?;
    let members = metadata["workspace_members"].as_array()?;
    let id_of = |name: &str, among: &mut dyn Iterator<Item = &Value>| {
        among
            .filter(|candidate| candidate["name"] == name)
            .find_map(|candidate| candidate["id"].as_str().map(str::to_owned))
    };
    let member = id_of(
        package,
        &mut packages
            .iter()
            .filter(|candidate| members.contains(&candidate["id"])),
    )?;
    let node = metadata["resolve"]["nodes"]
        .as_array()?
        .iter()
        .find(|node| node["id"] == member.as_str())?;
    let depended: Vec<&Value> = node["deps"]
        .as_array()?
        .iter()
        .map(|dep| &dep["pkg"])
        .collect();
    let found = packages.iter().find(|candidate| {
        candidate["name"] == dependency && depended.contains(&&candidate["id"])
    })?;
    Path::new(found["manifest_path"].as_str()?)
        .parent()
        .map(Path::to_path_buf)
}

/// The shell's manifest: a workspace of its own, which the package's does not take in.
fn manifest(package: &str, library: &str, adapters: &[(&str, PathBuf)]) -> String {
    let dependencies: String = adapters
        .iter()
        .map(|(name, folder)| {
            format!(
                "{name} = {{ path = {} }}\n",
                cargo::toml_string(&folder.to_string_lossy())
            )
        })
        .collect();
    format!(
        "# Written by cargo plugframe for the hot reload shell of {package}; written again at every build.\n\
         [package]\n\
         name = {}\n\
         version = \"0.0.0\"\n\
         edition = \"2024\"\n\
         publish = false\n\
         \n\
         [lib]\n\
         name = {}\n\
         path = \"lib.rs\"\n\
         crate-type = [\"cdylib\"]\n\
         \n\
         [dependencies]\n\
         {dependencies}\
         \n\
         [workspace]\n",
        cargo::toml_string(&format!("{package}-hot-reload")),
        cargo::toml_string(library),
    )
}

/// The shell's source: the entry points of `formats`, which load `library`.
fn source(package: &Package, formats: &[Format], library: &Path) -> String {
    // Rust's string literals, as `Debug` writes them.
    let arguments = format!(
        "{:?}, {:?}, {:?}",
        library.to_string_lossy(),
        package.bundle_name,
        package.version
    );
    let entries: String = formats
        .iter()
        .map(|&format| {
            format!(
                "{}::__hot_reload_shell!({arguments});\n",
                adapter(format).replace('-', "_")
            )
        })
        .collect();
    format!(
        "//! The hot reload shell of {name}, which cargo plugframe writes at every build.\n\
         \n\
         /// What cargo plugframe knows a hot reload shell's binary by.\n\
         #[unsafe(no_mangle)]\n\
         #[allow(non_upper_case_globals)]\n\
         pub static {MARKER}: u8 = 1;\n\
         \n\
         {entries}",
        name = package.name,
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::glue::tests::write_package;

    #[test]
    fn the_adapter_found_is_the_one_the_package_depends_on() {
        let metadata = json!({
            "workspace_members": ["plugin"],
            "packages": [
                { "name": "plugin", "id": "plugin", "manifest_path": "/w/plugin/Cargo.toml" },
                { "name": "plugframe-clap", "id": "old", "manifest_path": "/r/old/Cargo.toml" },
                { "name": "plugframe-clap", "id": "new", "manifest_path": "/r/new/Cargo.toml" },
            ],
            "resolve": { "nodes": [ { "id": "plugin", "deps": [ { "pkg": "new" } ] } ] },
        });
        assert_eq!(
            dependency(&metadata, "plugin", "plugframe-clap"),
            Some(PathBuf::from("/r/new"))
        );
        assert_eq!(dependency(&metadata, "plugin", "plugframe-vst3"), None);
    }

    #[test]
    fn an_adapter_a_feature_brings_is_found_with_the_feature() {
        let workspace = tempfile::tempdir().expect("the test's temporary folder can be written");
        write_package(
            workspace.path(),
            "[package]\nname = \"plugin\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nplugframe-clap = { path = \"clap\", optional = true }\n\n\
             [features]\nclap = [\"dep:plugframe-clap\"]\n\n[workspace]\n",
        );
        let clap = workspace.path().join("clap");
        write_package(
            &clap,
            "[package]\nname = \"plugframe-clap\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let mut package = crate::package::tests::package(None, None);
        package.workspace_root = workspace.path().to_path_buf();
        let found = |features: Option<&str>| {
            let build = cargo::Build {
                features: features.map(str::to_owned),
                hot_reload: true,
                ..cargo::Build::default()
            };
            adapters(&package, &build, &[Format::Clap])
        };
        assert!(matches!(
            found(None),
            Err(Error::Build(BuildError::NoAdapter("plugframe-clap")))
        ));
        let Ok(adapters) = found(Some("clap")) else {
            panic!("the feature brings the adapter in");
        };
        let [(name, folder)] = adapters.as_slice() else {
            panic!("one format has one adapter");
        };
        assert_eq!(*name, "plugframe-clap");
        assert_eq!(fs::canonicalize(folder).ok(), fs::canonicalize(&clap).ok());
    }

    #[test]
    fn a_shell_is_known_by_its_marker() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let (shell, plugin) = (folder.path().join("shell"), folder.path().join("plugin"));
        fs::write(&shell, format!("\0\0{MARKER}\0"))
            .expect("the test's temporary folder can be written");
        fs::write(&plugin, "\0plugframe_hot_reload\0")
            .expect("the test's temporary folder can be written");
        assert!(matches!(
            refuse_shell(&shell),
            Err(ValidationError::HotReloadShell(binary)) if binary == shell
        ));
        assert!(refuse_shell(&plugin).is_ok());
    }
}
