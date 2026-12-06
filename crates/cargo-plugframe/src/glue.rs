//! plugframe-glue's sources, which the AU and AAX bundles are built from: those of the plugframe-glue the package
//! depends on, wherever cargo put it, so that the C++ and the Rust library are of one version.
//!
//! The CMake build folder outlives a change of plugframe-glue, whose sources then are in another folder; CMake refuses a
//! build folder it configured from other sources, so such a folder is removed before configuring.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::cargo;
use crate::errors;
use crate::package::Package;

const GLUE_PACKAGE: &str = "plugframe-glue";
/// The cache CMake writes in a build folder, and its line naming the sources the folder was configured from.
const CMAKE_CACHE: &str = "CMakeCache.txt";
const CACHED_SOURCE: &str = "CMAKE_HOME_DIRECTORY:INTERNAL=";

/// Removes `build`, a CMake build folder, if it was configured from sources other than `source`, or from sources no
/// longer there; a folder configured from `source` is kept, so that only what changed is built again. The two are
/// compared as the file system resolves them, since CMake writes its own spelling of a path (`C:/` on Windows, without
/// macOS's `/private`).
pub(crate) fn clear_stale_build(build: &Path, source: &Path) -> Result<(), String> {
    let Ok(cache) = fs::read_to_string(build.join(CMAKE_CACHE)) else {
        return Ok(());
    };
    let configured = cache
        .lines()
        .find_map(|line| line.strip_prefix(CACHED_SOURCE))
        .and_then(|cached| fs::canonicalize(cached).ok());
    if configured.is_some() && configured == fs::canonicalize(source).ok() {
        return Ok(());
    }
    fs::remove_dir_all(build)
        .map_err(|error| format!("{}: {error}", errors::CMAKE_BUILD_NOT_REMOVED))
}

/// The folder of the plugframe-glue the package depends on, as `cargo metadata` names it, with the lockfile as it is
/// when `build` asks for that.
pub(crate) fn folder(package: &Package, build: &cargo::Build) -> Result<PathBuf, String> {
    let mut command = Command::new(cargo::program());
    command
        .args(["metadata", "--format-version", "1"])
        .current_dir(&package.workspace_root);
    if build.locked {
        command.arg("--locked");
    }
    let output = command
        .output()
        .map_err(|error| format!("{}: {error}", errors::METADATA_RUNS))?;
    if !output.status.success() {
        return Err(format!(
            "{}: {}",
            errors::METADATA_FAILED,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{}: {error}", errors::METADATA_READS))?;
    metadata["packages"]
        .as_array()
        .and_then(|packages| {
            packages
                .iter()
                .find(|package| package["name"] == GLUE_PACKAGE)
        })
        .and_then(|glue| glue["manifest_path"].as_str())
        .and_then(|manifest| Path::new(manifest).parent())
        .map(Path::to_path_buf)
        .ok_or_else(|| errors::GLUE_NOT_FOUND.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of CMake sources that configure without a compiler, named `name`, in `parent`.
    fn sources(parent: &Path, name: &str) -> PathBuf {
        let folder = parent.join(name);
        fs::create_dir_all(&folder).expect(errors::TEST_FOLDER_WRITTEN);
        fs::write(
            folder.join("CMakeLists.txt"),
            "cmake_minimum_required(VERSION 3.20)\nproject(sources NONE)\n",
        )
        .expect(errors::TEST_FOLDER_WRITTEN);
        folder
    }

    /// Whether CMake configures `build` from `source`.
    fn configures(build: &Path, source: &Path) -> bool {
        Command::new("cmake")
            .arg("-S")
            .arg(source)
            .arg("-B")
            .arg(build)
            .output()
            .expect(errors::TEST_CMAKE_RUNS)
            .status
            .success()
    }

    #[test]
    fn a_folder_configured_from_other_sources_configures_from_the_new_ones() {
        let folder = tempfile::tempdir().expect(errors::TEST_FOLDER_WRITTEN);
        let (old, new) = (sources(folder.path(), "old"), sources(folder.path(), "new"));
        let build = folder.path().join("build");
        assert!(configures(&build, &old));
        assert!(
            !configures(&build, &new),
            "CMake refuses the folder as it is"
        );
        clear_stale_build(&build, &new).expect(errors::TEST_FOLDER_WRITTEN);
        assert!(configures(&build, &new));
        let cache = fs::read_to_string(build.join(CMAKE_CACHE)).expect(errors::TEST_FOLDER_WRITTEN);
        let cached = cache
            .lines()
            .find_map(|line| line.strip_prefix(CACHED_SOURCE));
        assert_eq!(
            cached.and_then(|cached| fs::canonicalize(cached).ok()),
            fs::canonicalize(&new).ok()
        );
    }

    #[test]
    fn a_folder_configured_from_the_same_sources_is_kept() {
        let folder = tempfile::tempdir().expect(errors::TEST_FOLDER_WRITTEN);
        let source = sources(folder.path(), "sources");
        let build = folder.path().join("build");
        assert!(configures(&build, &source));
        let built = build.join("built");
        fs::write(&built, "").expect(errors::TEST_FOLDER_WRITTEN);
        clear_stale_build(&build, &source).expect(errors::TEST_FOLDER_WRITTEN);
        assert!(configures(&build, &source));
        assert!(built.exists());
    }

    #[test]
    fn a_folder_whose_sources_are_gone_is_removed() {
        let folder = tempfile::tempdir().expect(errors::TEST_FOLDER_WRITTEN);
        let (old, new) = (sources(folder.path(), "old"), sources(folder.path(), "new"));
        let build = folder.path().join("build");
        assert!(configures(&build, &old));
        fs::remove_dir_all(&old).expect(errors::TEST_FOLDER_WRITTEN);
        clear_stale_build(&build, &new).expect(errors::TEST_FOLDER_WRITTEN);
        assert!(!build.exists());
    }
}
