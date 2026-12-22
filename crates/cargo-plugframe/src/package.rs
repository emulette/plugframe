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
    /// The kind of plugin the bundles are built as.
    pub(crate) kind: Kind,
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

/// The kind of plugin, from `[package.metadata.plugframe] kind`, which the plugin's buses and MIDI make it: the AU and
/// AAX glue are built for it, and refuse a plugin of another kind as it loads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Audio in and out; the kind of a manifest that names none.
    Effect,
    /// Audio in and out, with notes and MIDI in.
    MidiControlledEffect,
    /// Audio out only.
    Instrument,
    /// Notes and MIDI only.
    MidiEffect,
}

impl Kind {
    const ALL: [Kind; 4] = [
        Kind::Effect,
        Kind::MidiControlledEffect,
        Kind::Instrument,
        Kind::MidiEffect,
    ];

    /// The kind's name in the manifest, which the glue's CMake builds take as `PF_KIND`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Effect => "effect",
            Kind::MidiControlledEffect => "midi-controlled-effect",
            Kind::Instrument => "instrument",
            Kind::MidiEffect => "midi-effect",
        }
    }

    /// The kind the manifest's `kind` names, an effect where it has none; an error for a value that names no kind.
    fn from_manifest(value: &Value) -> Result<Kind, String> {
        if value.is_null() {
            return Ok(Kind::Effect);
        }
        Kind::ALL
            .into_iter()
            .find(|kind| value.as_str() == Some(kind.name()))
            .ok_or_else(|| format!("{}: {value}", errors::KIND_UNKNOWN))
    }

    /// Whether the plugin has an audio input: an effect, with MIDI or without.
    pub(crate) fn is_effect(self) -> bool {
        matches!(self, Kind::Effect | Kind::MidiControlledEffect)
    }
}

/// What Pro Tools knows a plugin by, from `[package.metadata.plugframe.aax]`: its ids four characters each.
pub(crate) struct Aax {
    pub(crate) manufacturer: String,
    pub(crate) product: String,
    /// Each layout's ids, from `[package.metadata.plugframe.aax.layouts]`, in the order of their names.
    pub(crate) layouts: Vec<AaxLayout>,
    /// The keys `layouts` replaced that the manifest still has.
    pub(crate) replaced: Vec<&'static str>,
    /// The analysis AudioSuite plugin's id, for a plugin with an analysis.
    pub(crate) analysis: Option<String>,
    /// Whether Pro Tools runs the analysis before every render, as the manifest's `analysis-required = true` asks; the
    /// analysis is the user's to run, with Analyze, unless it does.
    pub(crate) analysis_required: bool,
    /// Whether the manifest has the `analysis-renders` key, which is an error: an analysis AudioSuite plugin always
    /// renders through the processing, as the plugin's one AudioSuite plugin.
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
    /// Whether Pro Tools offers the plugin in multi-mono, an instance a channel of a track of more than one; it does
    /// unless the manifest's `multi-mono` is `false`.
    pub(crate) multi_mono: bool,
    /// Whether the page table lays the parameters out by their groups on pages of the sizes control surfaces show, as
    /// the manifest's `group-pages = true` asks; one control a page alone unless it does.
    pub(crate) group_pages: bool,
    /// Whether the processing AudioSuite plugin renders without handles, and so ends its clips the plugin's tail after
    /// the selection, as the manifest's `disable-handles = true` asks; with handles, the tail in the one after, unless it
    /// does.
    pub(crate) disable_handles: bool,
}

/// One layout's ids, as the manifest names the layout.
pub(crate) struct AaxLayout {
    pub(crate) name: String,
    /// The insert's id; `None` where the manifest gives none.
    pub(crate) insert: Option<String>,
    /// The processing AudioSuite plugin's id; `None` for a plugin without one.
    pub(crate) audiosuite: Option<String>,
}

/// The keys of `[package.metadata.plugframe.aax]` that its `layouts` table replaced.
const AAX_REPLACED: [&str; 4] = ["mono", "stereo", "audiosuite-mono", "audiosuite-stereo"];

/// What the AU registry knows a plugin by, from `[package.metadata.plugframe.au]`.
#[cfg_attr(
    windows,
    expect(dead_code, reason = "Audio Units are built on macOS only")
)]
pub(crate) struct Au {
    /// Four characters each.
    pub(crate) subtype: String,
    pub(crate) manufacturer: String,
    /// The vendor's name, shown before the plugin's.
    pub(crate) vendor: String,
    pub(crate) description: String,
}

/// Whether the manifest's `multi-mono` lets Pro Tools offer the plugin in multi-mono: unless it is `false`; an error for
/// a value other than `true` and `false`.
fn multi_mono(value: &Value) -> Result<bool, String> {
    if value.is_null() {
        return Ok(true);
    }
    value
        .as_bool()
        .ok_or_else(|| format!("{}: {value}", errors::AAX_MULTI_MONO_NOT_BOOL))
}

/// Whether the manifest's `group-pages` asks for pages by the parameters' groups: where it is `true`; an error for a
/// value other than `true` and `false`.
fn group_pages(value: &Value) -> Result<bool, String> {
    if value.is_null() {
        return Ok(false);
    }
    value
        .as_bool()
        .ok_or_else(|| format!("{}: {value}", errors::AAX_GROUP_PAGES_NOT_BOOL))
}

/// Whether the manifest's `disable-handles` turns off the processing AudioSuite plugin's handles: where it is `true`;
/// an error for a value other than `true` and `false`.
fn disable_handles(value: &Value) -> Result<bool, String> {
    if value.is_null() {
        return Ok(false);
    }
    value
        .as_bool()
        .ok_or_else(|| format!("{}: {value}", errors::AAX_DISABLE_HANDLES_NOT_BOOL))
}

/// Whether the manifest's `analysis-required` has Pro Tools analyse before every render: where it is `true`; an error
/// for a value other than `true` and `false`.
fn analysis_required(value: &Value) -> Result<bool, String> {
    if value.is_null() {
        return Ok(false);
    }
    value.as_bool().ok_or_else(|| {
        format!(
            "[package.metadata.plugframe.aax] analysis-required is neither true nor false: {value}"
        )
    })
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
    read(&metadata, name)
}

/// The plugin package named `name` in `metadata`, as `cargo metadata` gives it, or its one plugin package.
fn read(metadata: &Value, name: Option<&str>) -> Result<Package, String> {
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
        let kind = Kind::from_manifest(&plugframe["kind"])?;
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
                // Cargo has the description optional; the AU's names the plugin without one.
                description: text(&package["description"]).unwrap_or_else(|| bundle_name.clone()),
            }),
            _ => None,
        };
        let aax = &plugframe["aax"];
        let field = |name: &str| text(&aax[name]);
        let aax = match (
            field("manufacturer"),
            field("product"),
            field("vendor"),
            field("category"),
        ) {
            (Some(manufacturer), Some(product), Some(vendor), Some(category)) => {
                let effect_id = field("effect-id").unwrap_or_else(|| bundle_id.clone());
                Some(Aax {
                    manufacturer,
                    product,
                    layouts: aax["layouts"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(name, ids)| AaxLayout {
                            name: name.clone(),
                            insert: text(&ids["insert"]),
                            audiosuite: text(&ids["audiosuite"]),
                        })
                        .collect(),
                    replaced: AAX_REPLACED
                        .into_iter()
                        .filter(|key| !aax[*key].is_null())
                        .collect(),
                    analysis: field("analysis"),
                    analysis_required: analysis_required(&aax["analysis-required"])?,
                    analysis_renders: !aax["analysis-renders"].is_null(),
                    vendor,
                    category,
                    analysis_effect_id: field("analysis-effect-id")
                        .unwrap_or_else(|| format!("{effect_id}.analysis")),
                    effect_id,
                    short_names: names(&aax["short-names"]).unwrap_or_default(),
                    multi_mono: multi_mono(&aax["multi-mono"])?,
                    group_pages: group_pages(&aax["group-pages"])?,
                    disable_handles: disable_handles(&aax["disable-handles"])?,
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
            kind,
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
    let [package] = <[Package; 1]>::try_from(found).map_err(|found| {
        if found.is_empty() {
            "no plugin package: name one with -p, whose library is a cdylib and whose manifest has [package.metadata.plugframe] with name and bundle-id"
        } else {
            "the workspace has more than one plugin package: name one with -p"
        }
        .to_owned()
    })?;
    package.check_name()?;
    package.check_codes()?;
    Ok(package)
}

impl Package {
    /// The version the AU and the AAX plugin are built with: the package's numbers alone, without a pre-release or build
    /// metadata, which CMake's `project` does not take, as `1.2.3` of `1.2.3-beta.1`.
    ///
    /// # Errors
    ///
    /// An error for a version past what AU's and AAX's version numbers hold, a byte for the minor version and for the
    /// patch and two for the major version, which would run into the number beside it.
    pub(crate) fn glue_version(&self) -> Result<String, String> {
        let core = self.version.split(['-', '+']).next().unwrap_or_default();
        let numbers: Vec<Option<u64>> = core.split('.').map(|number| number.parse().ok()).collect();
        match numbers[..] {
            [Some(major), Some(minor), Some(patch)]
                if major <= u64::from(u16::MAX)
                    && minor <= u64::from(u8::MAX)
                    && patch <= u64::from(u8::MAX) =>
            {
                Ok(format!("{major}.{minor}.{patch}"))
            }
            _ => Err(format!(
                "the package's version is past what an AU's and an AAX plugin's version holds: a major version up to 65535, and a minor version and a patch up to 255 each: {}",
                self.version
            )),
        }
    }

    /// An error for a `name` that is not one file name on every system the bundles are built on: the bundles' paths
    /// join it, so a separator or `..` would put a bundle, and the build's removal of an old one, outside
    /// `target/bundles`. A name Windows keeps for a device, with an extension or not, names the device, and one that
    /// starts with a dot hides the bundle on macOS, where hosts scanning for plugins pass it by.
    fn check_name(&self) -> Result<(), String> {
        let name = &self.bundle_name;
        let stem = name.split('.').next().unwrap_or_default().trim_end();
        let device = ["CON", "PRN", "AUX", "NUL"]
            .iter()
            .any(|device| stem.eq_ignore_ascii_case(device))
            || ["COM", "LPT"].iter().any(|port| {
                stem.len() == 4
                    && stem
                        .get(..3)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(port))
                    && stem
                        .get(3..)
                        .is_some_and(|digit| ('1'..='9').any(|one| digit.starts_with(one)))
            });
        let unfit = name.is_empty()
            || name.starts_with('.')
            || device
            || name.ends_with(['.', ' '])
            || name.contains(|character: char| {
                character.is_control()
                    || ['/', '\\', '<', '>', ':', '"', '|', '?', '*'].contains(&character)
            });
        if unfit {
            return Err(format!(
                "[package.metadata.plugframe] name is not a file name the bundles can have: give one without / \\ < > : \" | ? * or control characters, not starting with a dot or ending in a dot or a space, and not a name Windows keeps for a device, as CON, NUL or COM1: name = {name:?}"
            ));
        }
        Ok(())
    }

    /// An error naming the first of the AU's and AAX's codes that is not four ASCII characters, as the AU registry and
    /// Pro Tools take a code: a longer or shorter one would build into another code, or none; or that has a character
    /// the AAX build's C character literal or the AU's property list would take for another; or the first AAX plugin id,
    /// an insert's, an AudioSuite plugin's or the analysis plugin's, that another has too.
    fn check_codes(&self) -> Result<(), String> {
        let au = self.au.iter().flat_map(|au| {
            [
                ("au.subtype".to_owned(), &au.subtype),
                ("au.manufacturer".to_owned(), &au.manufacturer),
            ]
        });
        let aax = self.aax.iter().flat_map(|aax| {
            [
                ("aax.manufacturer".to_owned(), &aax.manufacturer),
                ("aax.product".to_owned(), &aax.product),
            ]
            .into_iter()
            .chain(
                aax.analysis
                    .iter()
                    .map(|code| ("aax.analysis".to_owned(), code)),
            )
            .chain(aax.layouts.iter().flat_map(|layout| {
                [
                    ("insert", &layout.insert),
                    ("audiosuite", &layout.audiosuite),
                ]
                .into_iter()
                .filter_map(|(kind, code)| {
                    Some((
                        format!("aax.layouts.\"{}\".{kind}", layout.name),
                        code.as_ref()?,
                    ))
                })
            }))
        });
        let codes: Vec<(String, &String)> = au.chain(aax).collect();
        if let Some((field, code)) = codes.iter().find(|(_, code)| {
            code.len() != 4
                || !code
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() || byte == b' ')
        }) {
            return Err(format!(
                "{}: {field} = {code:?}",
                errors::CODE_NOT_FOUR_CHARACTERS
            ));
        }
        if let Some((field, code)) = codes
            .iter()
            .find(|(_, code)| code.contains(['\'', '\\', '&', '<', '>']))
        {
            return Err(format!("{}: {field} = {code:?}", errors::CODE_UNQUOTABLE));
        }
        let plugins: Vec<&(String, &String)> = codes
            .iter()
            .filter(|(field, _)| {
                field == "aax.analysis"
                    || field.ends_with(".insert")
                    || field.ends_with(".audiosuite")
            })
            .collect();
        for (index, (field, code)) in plugins.iter().enumerate() {
            if let Some((other, _)) = plugins[index + 1..].iter().find(|(_, other)| other == code) {
                return Err(format!(
                    "{}: {field} and {other} = {code:?}",
                    errors::PLUGIN_ID_SHARED
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A package with `au` and `aax`, the rest as any package's.
    pub(crate) fn package(au: Option<Au>, aax: Option<Aax>) -> Package {
        Package {
            name: "plugin".to_owned(),
            library: "plugin".to_owned(),
            bundle_name: "Plugin".to_owned(),
            bundle_id: "com.example.plugin".to_owned(),
            version: "0.1.0".to_owned(),
            kind: Kind::Effect,
            workspace_root: PathBuf::new(),
            target_directory: PathBuf::new(),
            formats: None,
            copyright: None,
            resources: Vec::new(),
            au,
            aax,
        }
    }

    /// `cargo metadata`'s JSON of one plugin package named `name` with `description`, if any, and an AU.
    fn metadata(name: &str, description: Option<&str>) -> Value {
        serde_json::json!({
            "workspace_root": "/work",
            "target_directory": "/work/target",
            "packages": [{
                "name": "plugin",
                "version": "0.1.0",
                "description": description,
                "manifest_path": "/work/plugin/Cargo.toml",
                "targets": [{ "name": "plugin", "crate_types": ["cdylib"] }],
                "metadata": { "plugframe": {
                    "name": name,
                    "bundle-id": "com.example.plugin",
                    "au": { "subtype": "Plug", "manufacturer": "Exmp", "vendor": "Example" },
                } },
            }],
        })
    }

    #[test]
    fn a_name_that_is_no_file_name_is_refused() {
        let read_named = |name| read(&metadata(name, None), None);
        assert!(read_named("Gain").is_ok());
        assert!(read_named("Gain 2.0").is_ok());
        assert!(read_named("Console").is_ok());
        assert!(read_named("COM10").is_ok());
        for name in [
            "",
            ".",
            "..",
            "../Gain",
            "/tmp/Gain",
            "Gain/Pro",
            "Gain\\Pro",
            "Gain:Pro",
            "Gain.",
            "Gain\n",
            ".Gain",
            "nul",
            "Con.Gain",
            "COM1",
            "lpt9",
        ] {
            assert!(read_named(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn an_au_without_a_description_is_described_by_its_name() {
        let described = |description| {
            read(&metadata("Plugin", description), None)
                .ok()
                .and_then(|package| package.au)
                .map(|au| au.description)
        };
        assert_eq!(described(None).as_deref(), Some("Plugin"));
        assert_eq!(described(Some("A gain")).as_deref(), Some("A gain"));
    }

    #[test]
    fn the_glue_s_version_is_the_numbers_alone_within_a_byte_each() {
        let version = |version: &str| {
            Package {
                version: version.to_owned(),
                ..package(None, None)
            }
            .glue_version()
        };
        assert_eq!(version("1.2.3").as_deref(), Ok("1.2.3"));
        assert_eq!(version("1.0.0-beta.1").as_deref(), Ok("1.0.0"));
        assert_eq!(version("2.5.0+build.7").as_deref(), Ok("2.5.0"));
        assert_eq!(version("65535.255.255").as_deref(), Ok("65535.255.255"));
        assert!(version("1.256.0").is_err(), "a minor version past a byte");
        assert!(version("1.0.256").is_err());
        assert!(version("65536.0.0").is_err());
    }

    fn au(subtype: &str) -> Au {
        Au {
            subtype: subtype.to_owned(),
            manufacturer: "Exmp".to_owned(),
            vendor: "Example".to_owned(),
            description: "Plugin".to_owned(),
        }
    }

    /// Pro Tools' ids: an insert and an AudioSuite plugin for each of `layouts`' ids, and `analysis`.
    fn aax(layouts: &[(&str, &str)], analysis: Option<&str>) -> Aax {
        Aax {
            manufacturer: "Exmp".to_owned(),
            product: "Plug".to_owned(),
            layouts: layouts
                .iter()
                .enumerate()
                .map(|(index, (insert, audiosuite))| AaxLayout {
                    name: format!("layout {index}"),
                    insert: Some((*insert).to_owned()),
                    audiosuite: Some((*audiosuite).to_owned()),
                })
                .collect(),
            replaced: Vec::new(),
            analysis: analysis.map(str::to_owned),
            analysis_required: false,
            analysis_renders: false,
            vendor: "Example".to_owned(),
            category: "effect".to_owned(),
            effect_id: "com.example.plugin".to_owned(),
            analysis_effect_id: "com.example.plugin.analysis".to_owned(),
            short_names: Vec::new(),
            multi_mono: true,
            group_pages: false,
            disable_handles: false,
        }
    }

    #[test]
    fn the_kind_is_an_effect_unless_the_manifest_names_another() {
        assert_eq!(Kind::from_manifest(&Value::Null), Ok(Kind::Effect));
        for kind in Kind::ALL {
            assert_eq!(
                Kind::from_manifest(&Value::from(kind.name())),
                Ok(kind),
                "{}",
                kind.name()
            );
        }
        assert_eq!(
            Kind::from_manifest(&Value::from("synth")),
            Err(format!("{}: \"synth\"", errors::KIND_UNKNOWN))
        );
        assert_eq!(
            Kind::from_manifest(&Value::from(2)),
            Err(format!("{}: 2", errors::KIND_UNKNOWN))
        );
    }

    #[test]
    fn a_plugin_runs_in_multi_mono_unless_the_manifest_says_false_and_takes_no_other_value() {
        assert_eq!(multi_mono(&Value::Null), Ok(true));
        assert_eq!(multi_mono(&Value::from(true)), Ok(true));
        assert_eq!(multi_mono(&Value::from(false)), Ok(false));
        assert_eq!(
            multi_mono(&Value::from("no")),
            Err(format!("{}: \"no\"", errors::AAX_MULTI_MONO_NOT_BOOL))
        );
    }

    #[test]
    fn pages_go_by_groups_only_where_the_manifest_says_true_and_take_no_other_value() {
        assert_eq!(group_pages(&Value::Null), Ok(false));
        assert_eq!(group_pages(&Value::from(true)), Ok(true));
        assert_eq!(group_pages(&Value::from(false)), Ok(false));
        assert_eq!(
            group_pages(&Value::from(8)),
            Err(format!("{}: 8", errors::AAX_GROUP_PAGES_NOT_BOOL))
        );
    }

    #[test]
    fn handles_are_off_only_where_the_manifest_says_true_and_take_no_other_value() {
        assert_eq!(disable_handles(&Value::Null), Ok(false));
        assert_eq!(disable_handles(&Value::from(true)), Ok(true));
        assert_eq!(disable_handles(&Value::from(false)), Ok(false));
        assert_eq!(
            disable_handles(&Value::from(0)),
            Err(format!("{}: 0", errors::AAX_DISABLE_HANDLES_NOT_BOOL))
        );
    }

    fn refused(package: &Package) -> String {
        package.check_codes().expect_err("the codes are refused")
    }

    #[test]
    fn codes_of_four_characters_each_and_ids_of_their_own_are_taken() {
        let package = package(
            Some(au("Plg1")),
            Some(aax(&[("Pl1i", "Pl1a"), ("Pl2i", "Pl2a")], Some("Plan"))),
        );
        assert_eq!(package.check_codes(), Ok(()));
    }

    #[test]
    fn a_code_another_build_would_quote_as_another_is_refused() {
        for code in ["Pl'g", "Pl\\g", "P&lg", "<Plg", "Plg>"] {
            let error = refused(&package(Some(au(code)), None));
            assert!(error.starts_with(errors::CODE_UNQUOTABLE), "{error}");
            let error = refused(&package(None, Some(aax(&[(code, "Pl1a")], None))));
            assert!(error.contains("aax.layouts.\"layout 0\".insert"), "{error}");
        }
        let error = refused(&package(Some(au("Plg")), None));
        assert!(
            error.starts_with(errors::CODE_NOT_FOUR_CHARACTERS),
            "{error}"
        );
    }

    #[test]
    fn an_aax_plugin_id_another_has_too_is_refused() {
        for (layouts, analysis, fields) in [
            (
                &[("Pl1i", "Pl1a"), ("Pl1i", "Pl2a")][..],
                None,
                "aax.layouts.\"layout 0\".insert and aax.layouts.\"layout 1\".insert",
            ),
            (
                &[("Pl1i", "Pl1i")][..],
                None,
                "aax.layouts.\"layout 0\".insert and aax.layouts.\"layout 0\".audiosuite",
            ),
            (
                &[("Pl1i", "Pl1a")][..],
                Some("Pl1a"),
                "aax.analysis and aax.layouts.\"layout 0\".audiosuite",
            ),
        ] {
            let error = refused(&package(None, Some(aax(layouts, analysis))));
            assert!(error.starts_with(errors::PLUGIN_ID_SHARED), "{error}");
            assert!(error.contains(fields), "{error}");
        }
        // The manufacturer's and the product's codes are no plugin's ids.
        assert_eq!(
            package(None, Some(aax(&[("Exmp", "Plug")], None))).check_codes(),
            Ok(())
        );
    }
}
