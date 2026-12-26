//! What a VST3 bundle's `Contents/Resources` holds for hosts to read without loading the plugin: `moduleinfo.json`, the
//! plugin's own description with the bundle's name and version, and the pictures of the plugin the manifest's
//! `vst3.snapshots` names, for a host to show in its lists.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::errors::{BuildError, SnapshotError};
use crate::package::Package;

/// The file's name, in the bundle's resources.
const FILE: &str = "moduleinfo.json";
/// The pictures' folder, in the bundle's resources.
const SNAPSHOTS: &str = "Snapshots";
/// What a PNG file begins with.
const PNG: [u8; 8] = *b"\x89PNG\r\n\x1a\n";
/// The category of the class a host shows as the plugin.
const PLUGIN_CATEGORY: &str = "Audio Module Class";

/// A picture of the plugin, as the manifest's `vst3.snapshots` lists it.
#[derive(Debug, PartialEq)]
pub(crate) struct Snapshot {
    /// How many of its pixels a point of the screen it is for has: 2 for a screen of twice the density.
    scale: f64,
    /// The PNG file, in the package's folder.
    file: PathBuf,
}

/// The pictures of `table`, the manifest's `vst3.snapshots`, whose files are in `directory`, the smallest scale first;
/// none where there is no table.
pub(crate) fn snapshots(table: &Value, directory: &Path) -> Result<Vec<Snapshot>, SnapshotError> {
    if table.is_null() {
        return Ok(Vec::new());
    }
    let entries = table
        .as_object()
        .ok_or_else(|| SnapshotError::NoTable(table.clone()))?;
    let mut snapshots: Vec<Snapshot> = Vec::new();
    for (key, file) in entries {
        let scale = key
            .parse()
            .ok()
            .filter(|scale: &f64| scale.is_finite() && *scale > 0.0)
            .ok_or_else(|| SnapshotError::Scale(key.clone()))?;
        let file = file.as_str().ok_or_else(|| SnapshotError::NoFile {
            scale: key.clone(),
            value: file.clone(),
        })?;
        if snapshots.iter().any(|other| other.scale == scale) {
            return Err(SnapshotError::ScaleTwice(key.clone()));
        }
        snapshots.push(Snapshot {
            scale,
            file: directory.join(file),
        });
    }
    snapshots.sort_by(|one, other| one.scale.total_cmp(&other.scale));
    Ok(snapshots)
}

/// An error for the first of the package's pictures whose file is missing or is no PNG.
pub(crate) fn check_snapshots(package: &Package) -> Result<(), SnapshotError> {
    for Snapshot { file, .. } in &package.snapshots {
        let bytes = fs::read(file).map_err(|error| SnapshotError::Unread {
            file: file.clone(),
            error,
        })?;
        if !bytes.starts_with(&PNG) {
            return Err(SnapshotError::NotPng(file.clone()));
        }
    }
    Ok(())
}

/// Writes the package's module info, the plugin's description `module` with the bundle's name, version and pictures,
/// into `resources`, the VST3 bundle's, and copies the pictures there.
pub(crate) fn write(
    package: &Package,
    mut module: Value,
    resources: &Path,
) -> Result<(), BuildError> {
    let file = resources.join(FILE);
    let failed = |file: &Path| {
        let file = file.to_path_buf();
        move |error| BuildError::ModuleInfoNotWritten { file, error }
    };
    fs::create_dir_all(resources).map_err(failed(&file))?;
    module["Name"] = package.bundle_name.as_str().into();
    module["Version"] = package.version.as_str().into();
    let plugin = module["Classes"].as_array_mut().and_then(|classes| {
        classes
            .iter_mut()
            .find(|class| class["Category"] == PLUGIN_CATEGORY)
    });
    if let Some(plugin) = plugin
        && !package.snapshots.is_empty()
    {
        let class_id = plugin["CID"].as_str().unwrap_or_default().to_owned();
        let folder = resources.join(SNAPSHOTS);
        fs::create_dir_all(&folder).map_err(failed(&folder))?;
        let mut listed = Vec::new();
        for Snapshot { scale, file } in &package.snapshots {
            let name = snapshot_name(&class_id, *scale);
            let copy = folder.join(&name);
            fs::copy(file, &copy).map_err(failed(&copy))?;
            listed.push(json!({
                "Scale Factor": scale,
                "Path": format!("Contents/Resources/{SNAPSHOTS}/{name}"),
            }));
        }
        plugin["Snapshots"] = listed.into();
    }
    fs::write(&file, format!("{module:#}\n")).map_err(failed(&file))
}

/// The name a host finds the picture of `scale` of the class `class_id` by.
fn snapshot_name(class_id: &str, scale: f64) -> String {
    if scale == 1.0 {
        format!("{class_id}_snapshot.png")
    } else {
        // The debug form has a decimal for a whole number too.
        format!("{class_id}_snapshot_{scale:?}x.png")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::package::tests::package;

    /// A picture of `scale` in `file`.
    pub(crate) fn snapshot(scale: f64, file: PathBuf) -> Snapshot {
        Snapshot { scale, file }
    }

    /// A made-up plugin's description, whose class to show is not the first.
    pub(crate) fn module() -> Value {
        json!({
            "Factory Info": { "Vendor": "Example" },
            "Classes": [
                { "CID": "OTHER", "Category": "Plugin Compatibility Class" },
                { "CID": "PLUGIN", "Category": PLUGIN_CATEGORY, "Name": "Gain" },
            ],
        })
    }

    #[test]
    fn the_manifest_s_pictures_are_by_scale_from_the_package_s_folder() {
        let folder = Path::new("/plugin");
        assert_eq!(snapshots(&Value::Null, folder).ok(), Some(Vec::new()));
        let table = json!({ "2.0": "images/2x.png", "1": "images/1x.png" });
        assert_eq!(
            snapshots(&table, folder).ok(),
            Some(vec![
                snapshot(1.0, folder.join("images/1x.png")),
                snapshot(2.0, folder.join("images/2x.png")),
            ])
        );
    }

    #[test]
    fn a_scale_that_is_no_size_or_given_twice_and_a_picture_that_is_no_file_are_refused() {
        let read = |table: Value| snapshots(&table, Path::new("/plugin"));
        for scale in ["0", "-1", "inf", "NaN", "two", ""] {
            assert!(
                matches!(read(json!({ scale: "1x.png" })), Err(SnapshotError::Scale(refused)) if refused == scale),
                "{scale:?}"
            );
        }
        assert!(matches!(
            read(json!({ "1": "a.png", "1.0": "b.png" })),
            Err(SnapshotError::ScaleTwice(_))
        ));
        // `2.0 = "2x.png"`, unquoted, is a table 2 with a key 0 to TOML.
        assert!(matches!(
            read(json!({ "2": { "0": "2x.png" } })),
            Err(SnapshotError::NoFile { .. })
        ));
        assert!(matches!(
            read(json!("1x.png")),
            Err(SnapshotError::NoTable(_))
        ));
    }

    #[test]
    fn a_picture_that_is_missing_or_no_png_is_refused() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let file = folder.path().join("editor.png");
        let mut package = package(None, None);
        package.snapshots = vec![snapshot(1.0, file.clone())];
        assert!(matches!(
            check_snapshots(&package),
            Err(SnapshotError::Unread { .. })
        ));
        fs::write(&file, "GIF89a").expect("the test's temporary folder can be written");
        assert!(matches!(
            check_snapshots(&package),
            Err(SnapshotError::NotPng(_))
        ));
        fs::write(&file, PNG).expect("the test's temporary folder can be written");
        assert!(check_snapshots(&package).is_ok());
    }

    #[test]
    fn the_file_has_the_bundle_s_name_and_version_and_the_pictures_of_the_plugin_s_class() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let (small, large) = (folder.path().join("1x.png"), folder.path().join("2x.png"));
        fs::write(&small, "small").expect("the test's temporary folder can be written");
        fs::write(&large, "large").expect("the test's temporary folder can be written");
        let mut package = package(None, None);
        package.snapshots = vec![snapshot(1.0, small), snapshot(2.0, large)];
        let resources = folder.path().join("Resources");
        write(&package, module(), &resources).expect("the test's temporary folder can be written");
        let written = fs::read(resources.join(FILE)).expect("the file is written");
        let mut expected = module();
        expected["Name"] = "Plugin".into();
        expected["Version"] = "0.1.0".into();
        expected["Classes"][1]["Snapshots"] = json!([
            { "Scale Factor": 1.0, "Path": "Contents/Resources/Snapshots/PLUGIN_snapshot.png" },
            { "Scale Factor": 2.0, "Path": "Contents/Resources/Snapshots/PLUGIN_snapshot_2.0x.png" },
        ]);
        assert_eq!(serde_json::from_slice(&written).ok(), Some(expected));
        let copy = |name: &str| fs::read_to_string(resources.join("Snapshots").join(name)).ok();
        assert_eq!(copy("PLUGIN_snapshot.png").as_deref(), Some("small"));
        assert_eq!(copy("PLUGIN_snapshot_2.0x.png").as_deref(), Some("large"));
        assert_eq!(snapshot_name("PLUGIN", 1.5), "PLUGIN_snapshot_1.5x.png");
    }
}
