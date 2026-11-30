//! plugframe-glue's sources, which the AU and AAX bundles are built from: those of the plugframe-glue the package
//! depends on, wherever cargo put it, so that the C++ and the Rust library are of one version.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::cargo;
use crate::errors;
use crate::package::Package;

const GLUE_PACKAGE: &str = "plugframe-glue";

/// The folder of the plugframe-glue the package depends on, as `cargo metadata` names it.
pub(crate) fn folder(package: &Package) -> Result<PathBuf, String> {
    let output = Command::new(cargo::program())
        .args(["metadata", "--format-version", "1"])
        .current_dir(&package.workspace_root)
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
