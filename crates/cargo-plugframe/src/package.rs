//! The plugin package, as `cargo metadata` describes it.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

use crate::cargo;
use crate::errors;

/// A package whose library is a plugin.
pub(crate) struct Package {
    pub(crate) name: String,
    /// The library's name, as cargo names its file.
    pub(crate) library: String,
    /// The bundles' name.
    pub(crate) bundle_name: String,
    pub(crate) bundle_id: String,
    pub(crate) version: String,
    pub(crate) workspace_root: PathBuf,
    pub(crate) target_directory: PathBuf,
    /// The VST3 and CLAP formats `bundle` and `validate` make, by name; `None` for both.
    pub(crate) formats: Option<Vec<String>>,
    /// The copyright the macOS bundles show.
    pub(crate) copyright: Option<String>,
    /// Files every bundle carries in its resources, as third-party notices, from the package's folder.
    pub(crate) resources: Vec<PathBuf>,
    /// The AU's codes and names, when the manifest gives them.
    pub(crate) au: Option<Au>,
    /// Pro Tools' ids and names, when the manifest gives them.
    pub(crate) aax: Option<Aax>,
}

/// What Pro Tools knows a plugin by, from `[package.metadata.plugframe.aax]`: its ids four characters each.
pub(crate) struct Aax {
    pub(crate) manufacturer: String,
    pub(crate) product: String,
    pub(crate) mono: String,
    pub(crate) stereo: String,
    /// The processing AudioSuite plugin's mono and stereo ids; `None` each for a plugin without one.
    pub(crate) audiosuite_mono: Option<String>,
    pub(crate) audiosuite_stereo: Option<String>,
    /// The analysis AudioSuite plugin's id, for a plugin with an analysis.
    pub(crate) analysis: Option<String>,
    /// The analysis AudioSuite plugin renders through the processing too: it is the plugin's one AudioSuite plugin,
    /// in place of the processing one.
    pub(crate) analysis_renders: bool,
    /// The vendor's name, shown as the manufacturer's.
    pub(crate) vendor: String,
    /// The category Pro Tools lists the plugin in, as the manifest names it.
    pub(crate) category: String,
    /// The effect's id, by which Pro Tools keeps its settings; the bundle id when the manifest gives none.
    pub(crate) effect_id: String,
    /// The analysis AudioSuite plugin's effect id; the effect id and `.analysis` when the manifest gives none.
    pub(crate) analysis_effect_id: String,
    /// Shorter names, for where the name does not fit, longest first.
    pub(crate) short_names: Vec<String>,
}

/// What the AU registry knows a plugin by, from `[package.metadata.plugframe.au]`.
#[cfg_attr(windows, expect(dead_code))]
pub(crate) struct Au {
    /// Four characters each.
    pub(crate) subtype: String,
    pub(crate) manufacturer: String,
    /// The vendor's name, shown before the plugin's.
    pub(crate) vendor: String,
    pub(crate) description: String,
}

/// The workspace's plugin package named `name`, or its one plugin package.
pub(crate) fn find(name: Option<&str>) -> Result<Package, String> {
    let output = Command::new(cargo::program())
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .map_err(|error| format!("{}: {error}", errors::METADATA_RUNS))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{}: {error}", errors::METADATA_READS))?;
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let workspace_root = text(&metadata["workspace_root"]).ok_or(errors::METADATA_READS)?;
    let target_directory = text(&metadata["target_directory"]).ok_or(errors::METADATA_READS)?;
    let packages = metadata["packages"]
        .as_array()
        .ok_or(errors::METADATA_READS)?;
    let mut found = Vec::new();
    for package in packages {
        let Some(package_name) = text(&package["name"]) else {
            continue;
        };
        if name.is_some_and(|name| name != package_name) {
            continue;
        }
        let plugframe = &package["metadata"]["plugframe"];
        let library = package["targets"].as_array().and_then(|targets| {
            targets.iter().find_map(|target| {
                let cdylib = target["crate_types"]
                    .as_array()?
                    .iter()
                    .any(|kind| kind == "cdylib");
                cdylib.then(|| text(&target["name"]))?
            })
        });
        let (Some(library), Some(bundle_name), Some(bundle_id), Some(version)) = (
            library,
            text(&plugframe["name"]),
            text(&plugframe["bundle-id"]),
            text(&package["version"]),
        ) else {
            continue;
        };
        let directory = text(&package["manifest_path"])
            .map(PathBuf::from)
            .and_then(|manifest| manifest.parent().map(PathBuf::from))
            .unwrap_or_default();
        let names = |value: &Value| -> Option<Vec<String>> {
            value
                .as_array()
                .map(|names| names.iter().filter_map(text).collect())
        };
        let au = &plugframe["au"];
        let au = match (
            text(&au["subtype"]),
            text(&au["manufacturer"]),
            text(&au["vendor"]),
        ) {
            (Some(subtype), Some(manufacturer), Some(vendor)) => Some(Au {
                subtype,
                manufacturer,
                vendor,
                description: text(&package["description"]).unwrap_or_default(),
            }),
            _ => None,
        };
        let aax = &plugframe["aax"];
        let field = |name: &str| text(&aax[name]);
        let aax = match (
            field("manufacturer"),
            field("product"),
            field("mono"),
            field("stereo"),
            field("vendor"),
            field("category"),
        ) {
            (
                Some(manufacturer),
                Some(product),
                Some(mono),
                Some(stereo),
                Some(vendor),
                Some(category),
            ) => {
                let effect_id = field("effect-id").unwrap_or_else(|| bundle_id.clone());
                Some(Aax {
                    manufacturer,
                    product,
                    mono,
                    stereo,
                    audiosuite_mono: field("audiosuite-mono"),
                    audiosuite_stereo: field("audiosuite-stereo"),
                    analysis: field("analysis"),
                    analysis_renders: aax["analysis-renders"].as_bool().unwrap_or_default(),
                    vendor,
                    category,
                    analysis_effect_id: field("analysis-effect-id")
                        .unwrap_or_else(|| format!("{effect_id}.analysis")),
                    effect_id,
                    short_names: names(&aax["short-names"]).unwrap_or_default(),
                })
            }
            _ => None,
        };
        found.push(Package {
            name: package_name,
            library: library.replace('-', "_"),
            bundle_name,
            bundle_id,
            version,
            workspace_root: PathBuf::from(&workspace_root),
            target_directory: PathBuf::from(&target_directory),
            formats: names(&plugframe["formats"]),
            copyright: text(&plugframe["copyright"]),
            resources: names(&plugframe["resources"])
                .unwrap_or_default()
                .iter()
                .map(|resource| directory.join(resource))
                .collect(),
            au,
            aax,
        });
    }
    if found.len() != 1 {
        return Err(errors::PACKAGE_NOT_FOUND.to_owned());
    }
    let package = found
        .pop()
        .ok_or_else(|| errors::PACKAGE_NOT_FOUND.to_owned())?;
    package.check_codes()?;
    Ok(package)
}

impl Package {
    /// An error naming the first of the AU's and AAX's codes that is not four ASCII characters, as the AU registry and
    /// Pro Tools take a code: a longer or shorter one would build into another code, or none.
    fn check_codes(&self) -> Result<(), String> {
        let au = self.au.iter().flat_map(|au| {
            [
                ("au.subtype", &au.subtype),
                ("au.manufacturer", &au.manufacturer),
            ]
        });
        let aax = self.aax.iter().flat_map(|aax| {
            [
                ("aax.manufacturer", &aax.manufacturer),
                ("aax.product", &aax.product),
                ("aax.mono", &aax.mono),
                ("aax.stereo", &aax.stereo),
            ]
            .into_iter()
            .chain(
                [
                    ("aax.audiosuite-mono", &aax.audiosuite_mono),
                    ("aax.audiosuite-stereo", &aax.audiosuite_stereo),
                    ("aax.analysis", &aax.analysis),
                ]
                .into_iter()
                .filter_map(|(field, code)| Some((field, code.as_ref()?))),
            )
        });
        match au.chain(aax).find(|(_, code)| {
            code.len() != 4
                || !code
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() || byte == b' ')
        }) {
            Some((field, code)) => Err(format!(
                "{}: {field} = {code:?}",
                errors::CODE_NOT_FOUR_CHARACTERS
            )),
            None => Ok(()),
        }
    }
}
