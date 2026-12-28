//! plugframe-glue's sources, which the AU and AAX bundles are built from: those of the plugframe-glue the package
//! depends on, wherever cargo put it, so that the C++ and the Rust library are of one version, though another package
//! of the workspace depends on another plugframe-glue.
//!
//! The CMake build folder outlives a change of plugframe-glue, whose sources then are in another folder, and moves with
//! the project's; CMake refuses a build folder it configured from other sources or in another place, so such a folder is
//! removed before configuring.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::cargo;
use crate::errors::{BuildError, Error};
use crate::package::Package;

const GLUE_PACKAGE: &str = "plugframe-glue";
/// This cargo-plugframe's version, which it passes to the glue's build: glue up to 0.3.6 does not build without it, and
/// later glue writes it in the build's log.
pub(crate) const CARGO_PLUGFRAME_VERSION: &str = env!("CARGO_PKG_VERSION");
/// The cache CMake writes in a build folder, and its lines naming the sources the folder was configured from and the
/// folder itself.
const CMAKE_CACHE: &str = "CMakeCache.txt";
const CACHED_SOURCE: &str = "CMAKE_HOME_DIRECTORY:INTERNAL=";
const CACHED_BUILD: &str = "CMAKE_CACHEFILE_DIR:INTERNAL=";

/// Removes `build`, a CMake build folder, if it was configured from sources other than `source` or no longer there, or
/// where another folder was, as before the project was moved; one configured there from `source` is kept, so that only
/// what changed is built again. The folders are compared as the file system resolves them, since CMake writes its own spelling of a path (`C:/` on Windows, without
/// macOS's `/private`).
pub(crate) fn clear_stale_build(build: &Path, source: &Path) -> Result<(), BuildError> {
    let Ok(cache) = fs::read_to_string(build.join(CMAKE_CACHE)) else {
        return Ok(());
    };
    let is_cached = |line_start: &str, folder: &Path| {
        let cached = cache
            .lines()
            .find_map(|line| line.strip_prefix(line_start))
            .and_then(|cached| fs::canonicalize(cached).ok());
        cached.is_some() && cached == fs::canonicalize(folder).ok()
    };
    if is_cached(CACHED_SOURCE, source) && is_cached(CACHED_BUILD, build) {
        return Ok(());
    }
    fs::remove_dir_all(build).map_err(BuildError::StaleBuildNotRemoved)
}

/// The folder of the plugframe-glue the package depends on, with the features `build` gives.
pub(crate) fn folder(package: &Package, build: &cargo::Build) -> Result<PathBuf, Error> {
    let metadata = cargo::metadata(package, build)?;
    glue_manifest(&metadata, &package.name)
        .and_then(|manifest| Path::new(manifest).parent())
        .map(Path::to_path_buf)
        .ok_or_else(|| BuildError::NoGlue.into())
}

/// The manifest of the plugframe-glue the workspace's package `name` depends on, in `cargo metadata`'s output: the
/// nearest in its normal dependencies, its own before those of a crate it depends on; a dev- or build-dependency's glue
/// is not the one its library links.
fn glue_manifest<'a>(metadata: &'a Value, name: &str) -> Option<&'a str> {
    let packages = metadata["packages"].as_array()?;
    let members = metadata["workspace_members"].as_array()?;
    let nodes = metadata["resolve"]["nodes"].as_array()?;
    let by_id = |id: &Value| packages.iter().find(|package| package["id"] == *id);
    let own = members
        .iter()
        .filter_map(by_id)
        .find(|package| package["name"] == name)?;
    let mut seen = vec![&own["id"]];
    let mut next = VecDeque::from([&own["id"]]);
    while let Some(id) = next.pop_front() {
        let node = nodes.iter().find(|node| node["id"] == *id)?;
        let normal = |dep: &&Value| {
            dep["dep_kinds"]
                .as_array()
                .is_none_or(|kinds| kinds.iter().any(|kind| kind["kind"].is_null()))
        };
        for dependency in node["deps"]
            .as_array()?
            .iter()
            .filter(normal)
            .map(|dep| &dep["pkg"])
        {
            if seen.contains(&dependency) {
                continue;
            }
            if let Some(glue) = by_id(dependency).filter(|dep| dep["name"] == GLUE_PACKAGE) {
                return glue["manifest_path"].as_str();
            }
            seen.push(dependency);
            next.push_back(dependency);
        }
    }
    None
}

/// For a hot reload shell, as `build` asks: the package's dynamic library, which cargo built beside its static
/// `library`, and which the bundle loads, and loads again as it changes, in place of linking the static one. Empty
/// otherwise, which CMake takes for none.
pub(crate) fn reload_library(
    library: &Path,
    build: &crate::cargo::Build,
) -> Result<String, BuildError> {
    if !build.hot_reload {
        return Ok(String::new());
    }
    Ok(dynamic_library(library)?.to_string_lossy().into_owned())
}

/// The package's dynamic library, which cargo built beside its static `library`.
pub(crate) fn dynamic_library(library: &Path) -> Result<PathBuf, BuildError> {
    #[cfg(target_os = "macos")]
    let dynamic = library.with_extension("dylib");
    #[cfg(windows)]
    let dynamic = library.with_extension("dll");
    #[cfg(target_os = "linux")]
    let dynamic = library.with_extension("so");
    if !dynamic.exists() {
        return Err(BuildError::NoDynamicLibrary(dynamic));
    }
    Ok(dynamic)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::process::Command;

    use serde_json::json;

    use super::*;

    #[test]
    fn the_glue_is_the_one_the_package_depends_on() {
        let package = |id: &str, name: &str, manifest: &str| json!({ "id": id, "name": name, "manifest_path": manifest });
        let metadata = json!({
            "packages": [
                package("old-glue", GLUE_PACKAGE, "/registry/plugframe-glue-0.1.0/Cargo.toml"),
                package("other", "other-plugin", "/workspace/other/Cargo.toml"),
                package("new-glue", GLUE_PACKAGE, "/registry/plugframe-glue-0.2.1/Cargo.toml"),
                package("plugin", "plugin", "/workspace/plugin/Cargo.toml"),
            ],
            "workspace_members": ["other", "plugin"],
            "resolve": { "nodes": [
                { "id": "other", "deps": [{ "name": "plugframe_glue", "pkg": "old-glue" }] },
                { "id": "plugin", "deps": [{ "name": "plugframe_glue", "pkg": "new-glue" }] },
            ] },
        });
        assert_eq!(
            glue_manifest(&metadata, "plugin"),
            Some("/registry/plugframe-glue-0.2.1/Cargo.toml")
        );
        assert_eq!(
            glue_manifest(&metadata, "other-plugin"),
            Some("/registry/plugframe-glue-0.1.0/Cargo.toml")
        );
        assert_eq!(glue_manifest(&metadata, "missing"), None);
    }

    #[test]
    fn a_glue_reached_through_another_crate_is_found() {
        let package = |id: &str, name: &str, manifest: &str| json!({ "id": id, "name": name, "manifest_path": manifest });
        let metadata = json!({
            "packages": [
                package("glue", GLUE_PACKAGE, "/registry/plugframe-glue-0.2.1/Cargo.toml"),
                package("common", "common", "/workspace/common/Cargo.toml"),
                package("plugin", "plugin", "/workspace/plugin/Cargo.toml"),
            ],
            "workspace_members": ["common", "plugin"],
            "resolve": { "nodes": [
                { "id": "plugin", "deps": [{ "name": "common", "pkg": "common" }] },
                { "id": "common", "deps": [{ "name": "plugframe_glue", "pkg": "glue" }] },
                { "id": "glue", "deps": [] },
            ] },
        });
        assert_eq!(
            glue_manifest(&metadata, "plugin"),
            Some("/registry/plugframe-glue-0.2.1/Cargo.toml")
        );
    }

    #[test]
    fn a_glue_a_dev_dependency_brings_is_not_the_package_s() {
        let package = |id: &str, name: &str, manifest: &str| json!({ "id": id, "name": name, "manifest_path": manifest });
        let normal = json!([{ "kind": null, "target": null }]);
        let dev = json!([{ "kind": "dev", "target": null }]);
        let metadata = json!({
            "packages": [
                package("old-glue", GLUE_PACKAGE, "/registry/plugframe-glue-0.2.0/Cargo.toml"),
                package("glue", GLUE_PACKAGE, "/registry/plugframe-glue-0.2.1/Cargo.toml"),
                package("checks", "checks", "/workspace/checks/Cargo.toml"),
                package("common", "common", "/workspace/common/Cargo.toml"),
                package("plugin", "plugin", "/workspace/plugin/Cargo.toml"),
            ],
            "workspace_members": ["checks", "common", "plugin"],
            "resolve": { "nodes": [
                { "id": "plugin", "deps": [
                    { "name": "checks", "pkg": "checks", "dep_kinds": dev },
                    { "name": "common", "pkg": "common", "dep_kinds": normal },
                ] },
                { "id": "checks", "deps": [{ "name": "plugframe_glue", "pkg": "old-glue", "dep_kinds": normal }] },
                { "id": "common", "deps": [{ "name": "plugframe_glue", "pkg": "glue", "dep_kinds": normal }] },
                { "id": "old-glue", "deps": [] },
                { "id": "glue", "deps": [] },
            ] },
        });
        assert_eq!(
            glue_manifest(&metadata, "plugin"),
            Some("/registry/plugframe-glue-0.2.1/Cargo.toml")
        );
    }

    /// Writes the manifest `manifest` and an empty library of a package in `folder`.
    pub(crate) fn write_package(folder: &Path, manifest: &str) {
        fs::create_dir_all(folder.join("src")).expect("the test's temporary folder can be written");
        fs::write(folder.join("Cargo.toml"), manifest)
            .expect("the test's temporary folder can be written");
        fs::write(folder.join("src/lib.rs"), "")
            .expect("the test's temporary folder can be written");
    }

    #[test]
    fn a_glue_a_feature_of_a_workspace_s_package_brings_is_found_with_the_feature() {
        let workspace = tempfile::tempdir().expect("the test's temporary folder can be written");
        fs::write(
            workspace.path().join("Cargo.toml"),
            "[workspace]\nmembers = [\"plugin\", \"other\"]\nresolver = \"3\"\n",
        )
        .expect("the test's temporary folder can be written");
        write_package(
            &workspace.path().join("plugin"),
            "[package]\nname = \"plugin\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nplugframe-glue = { path = \"../glue\", optional = true }\n\n\
             [features]\nau = [\"dep:plugframe-glue\"]\n",
        );
        write_package(
            &workspace.path().join("other"),
            "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let glue = workspace.path().join("glue");
        write_package(
            &glue,
            "[package]\nname = \"plugframe-glue\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let mut package = crate::package::tests::package(None, None);
        package.workspace_root = workspace.path().to_path_buf();
        let build = |features: Option<&str>| cargo::Build {
            features: features.map(str::to_owned),
            ..cargo::Build::default()
        };
        assert!(
            matches!(
                folder(&package, &build(None)),
                Err(Error::Build(BuildError::NoGlue))
            ),
            "the package depends on no glue without the feature"
        );
        let found = folder(&package, &build(Some("au")));
        assert_eq!(
            found.ok().and_then(|found| fs::canonicalize(found).ok()),
            fs::canonicalize(&glue).ok()
        );
    }

    /// A folder of CMake sources that configure without a compiler, named `name`, in `parent`.
    fn sources(parent: &Path, name: &str) -> PathBuf {
        let folder = parent.join(name);
        fs::create_dir_all(&folder).expect("the test's temporary folder can be written");
        fs::write(
            folder.join("CMakeLists.txt"),
            "cmake_minimum_required(VERSION 3.20)\nproject(sources NONE)\n",
        )
        .expect("the test's temporary folder can be written");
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
            .expect("cmake runs")
            .status
            .success()
    }

    #[test]
    fn a_folder_configured_from_other_sources_configures_from_the_new_ones() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let (old, new) = (sources(folder.path(), "old"), sources(folder.path(), "new"));
        let build = folder.path().join("build");
        assert!(configures(&build, &old));
        assert!(
            !configures(&build, &new),
            "CMake refuses the folder as it is"
        );
        clear_stale_build(&build, &new).expect("the test's temporary folder can be written");
        assert!(configures(&build, &new));
    }

    #[test]
    fn a_folder_moved_with_the_project_configures_where_it_is() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let source = sources(folder.path(), "sources");
        let (before, after) = (folder.path().join("before"), folder.path().join("after"));
        assert!(configures(&before.join("build"), &source));
        fs::rename(&before, &after).expect("the test's temporary folder can be written");
        let build = after.join("build");
        assert!(
            !configures(&build, &source),
            "CMake refuses the folder as it is"
        );
        clear_stale_build(&build, &source).expect("the test's temporary folder can be written");
        assert!(configures(&build, &source));
    }

    #[test]
    fn a_folder_configured_from_the_same_sources_is_kept() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let source = sources(folder.path(), "sources");
        let build = folder.path().join("build");
        assert!(configures(&build, &source));
        let built = build.join("built");
        fs::write(&built, "").expect("the test's temporary folder can be written");
        clear_stale_build(&build, &source).expect("the test's temporary folder can be written");
        assert!(configures(&build, &source));
        assert!(built.exists());
    }

    #[test]
    fn a_folder_whose_sources_are_gone_is_removed() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let (old, new) = (sources(folder.path(), "old"), sources(folder.path(), "new"));
        let build = folder.path().join("build");
        assert!(configures(&build, &old));
        fs::remove_dir_all(&old).expect("the test's temporary folder can be written");
        clear_stale_build(&build, &new).expect("the test's temporary folder can be written");
        assert!(!build.exists());
    }
}
