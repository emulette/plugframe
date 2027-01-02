//! The plugin package, as `cargo metadata` describes it.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::aax::AUDIOSUITE_PROPERTIES;
use crate::cargo;
use crate::errors::{Error, ManifestError, MetadataError};
use crate::module_info::{self, Snapshot};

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
    /// The copyright the bundles show on macOS and Windows.
    pub(crate) copyright: Option<String>,
    /// Files every bundle carries in its resources, as third-party notices, from the package's folder.
    pub(crate) resources: Vec<PathBuf>,
    /// The pictures of the plugin the VST3 bundle carries for hosts to show.
    pub(crate) snapshots: Vec<Snapshot>,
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
    fn from_manifest(value: &Value) -> Result<Kind, ManifestError> {
        if value.is_null() {
            return Ok(Kind::Effect);
        }
        Kind::ALL
            .into_iter()
            .find(|kind| value.as_str() == Some(kind.name()))
            .ok_or_else(|| ManifestError::Kind(value.clone()))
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
    /// Whether Pro Tools offers the plugin in multi-mono, an instance a channel of a track of more than one, as the
    /// manifest's `multi-mono` says; without the key, `None`, it offers an effect that takes no notes and MIDI alone.
    pub(crate) multi_mono: Option<bool>,
    /// Whether the page table lays the parameters out by their groups on pages of the sizes control surfaces show, as
    /// the manifest's `group-pages = true` asks; one control a page alone unless it does.
    pub(crate) group_pages: bool,
    /// Whether the processing AudioSuite plugin renders without handles, and so ends its clips the plugin's tail after
    /// the selection, as the manifest's `disable-handles = true` asks; with handles, the tail in the one after, unless it
    /// does.
    pub(crate) disable_handles: bool,
    /// What the manifest says of the AudioSuite plugin's window and of how Pro Tools hands it the clips.
    pub(crate) audiosuite: AaxAudioSuite,
    /// Whether the plugin's output is always its input, as the manifest's `passes-audio = true` says of a meter's.
    pub(crate) passes_audio: bool,
    /// Whether Pro Tools lists the plugin in its menus, which the manifest's `show-in-menus = false` turns off.
    pub(crate) show_in_menus: bool,
}

/// The keys of `[package.metadata.plugframe.aax]` for the plugin's AudioSuite plugin, the processing or the analysis one.
#[derive(Default)]
pub(crate) struct AaxAudioSuite {
    /// Each of `aax::AUDIOSUITE_PROPERTIES`' keys the manifest has, with its value.
    pub(crate) flags: Vec<(&'static str, bool)>,
    /// What Pro Tools adds to the name of a rendered clip, 1 to 31 bytes.
    pub(crate) clip_suffix: Option<String>,
    /// The label of the window's Analyze button.
    pub(crate) analyze_label: Option<String>,
    /// The label of the window's Render button.
    pub(crate) render_label: Option<String>,
}

impl AaxAudioSuite {
    /// The most bytes of a `clip-suffix`, the longest suffix a plugin's own text may be.
    const MOST_SUFFIX_BYTES: usize = 31;

    /// The keys `aax`, the manifest's table, has; an error for a value a key does not take.
    fn from_manifest(aax: &Value) -> Result<AaxAudioSuite, ManifestError> {
        let mut flags = Vec::new();
        for (key, _, _) in AUDIOSUITE_PROPERTIES {
            if let Some(value) = flag(&aax[key], key)? {
                flags.push((key, value));
            }
        }
        let clip_suffix = line(&aax["clip-suffix"], "clip-suffix")?;
        if let Some(suffix) = clip_suffix
            .as_ref()
            .filter(|suffix| suffix.len() > Self::MOST_SUFFIX_BYTES)
        {
            return Err(ManifestError::AaxClipSuffix(suffix.clone()));
        }
        Ok(AaxAudioSuite {
            flags,
            clip_suffix,
            analyze_label: line(&aax["analyze-label"], "analyze-label")?,
            render_label: line(&aax["render-label"], "render-label")?,
        })
    }
}

/// One layout's ids, as the manifest names the layout.
pub(crate) struct AaxLayout {
    pub(crate) name: String,
    /// The insert's id; `None` where the manifest gives none.
    pub(crate) insert: Option<String>,
    /// The processing AudioSuite plugin's id; `None` for a plugin without one.
    pub(crate) audiosuite: Option<String>,
    /// The older inserts whose instances become this one's.
    pub(crate) replaces: Vec<AaxReplaced>,
}

/// An older plugin's insert, from a layout's `replaces`: its ids, four characters each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AaxReplaced {
    pub(crate) manufacturer: String,
    pub(crate) product: String,
    pub(crate) insert: String,
}

impl AaxReplaced {
    /// The older inserts of `value`, the `replaces` of the layout named `layout` of the plugin of `manufacturer` and
    /// `product`, whose codes an insert has that gives none.
    fn from_manifest(
        value: &Value,
        layout: &str,
        manufacturer: &str,
        product: &str,
    ) -> Result<Vec<Self>, ManifestError> {
        if value.is_null() {
            return Ok(Vec::new());
        }
        let refused = || ManifestError::AaxReplaces {
            layout: layout.to_owned(),
            value: value.clone(),
        };
        let code = |code: &Value, own: &str| match code {
            Value::Null => Ok(own.to_owned()),
            Value::String(code) => Ok(code.clone()),
            _ => Err(refused()),
        };
        let listed = value.as_array().ok_or_else(refused)?;
        listed
            .iter()
            .map(|replaced| {
                Ok(Self {
                    manufacturer: code(&replaced["manufacturer"], manufacturer)?,
                    product: code(&replaced["product"], product)?,
                    insert: replaced["insert"].as_str().ok_or_else(refused)?.to_owned(),
                })
            })
            .collect()
    }
}

/// The keys of `[package.metadata.plugframe.aax]` that its `layouts` table replaced.
const AAX_REPLACED: [&str; 4] = ["mono", "stereo", "audiosuite-mono", "audiosuite-stereo"];

/// What the AU registry knows a plugin by, from `[package.metadata.plugframe.au]`.
#[cfg_attr(
    not(target_os = "macos"),
    expect(dead_code, reason = "Audio Units are built on macOS only")
)]
pub(crate) struct Au {
    /// The kind of unit, where the manifest gives another than the plugin's.
    pub(crate) kind: Option<AuKind>,
    /// Four characters each.
    pub(crate) subtype: String,
    pub(crate) manufacturer: String,
    /// The vendor's name, shown before the plugin's.
    pub(crate) vendor: String,
    pub(crate) description: String,
    /// The older plugins whose place the unit takes.
    pub(crate) replaces: Vec<AuReplaced>,
    /// The icon file the bundle carries, where the manifest gives one.
    pub(crate) icon: Option<PathBuf>,
}

/// An older plugin whose place the unit takes, from `[[package.metadata.plugframe.au.replaces]]`.
#[cfg_attr(
    not(any(target_os = "macos", test)),
    expect(dead_code, reason = "Audio Units are built on macOS only")
)]
#[derive(Clone, Debug)]
pub(crate) struct AuReplaced {
    pub(crate) format: AuReplacedFormat,
    /// Four characters each; without a type, an older unit's is the plugin's own unit's.
    pub(crate) unit_type: Option<String>,
    pub(crate) subtype: String,
    pub(crate) manufacturer: String,
    /// Each parameter's number in the older plugin, with the id of the plugin's it becomes, in the order of the
    /// numbers.
    pub(crate) parameters: Vec<(u32, String)>,
}

/// What an older plugin is one of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuReplacedFormat {
    Au,
    Vst,
}

impl AuReplaced {
    /// The older plugins of `value`, the manifest's `au.replaces`; none where it has none.
    fn from_manifest(value: &Value) -> Result<Vec<Self>, ManifestError> {
        if value.is_null() {
            return Ok(Vec::new());
        }
        let listed = value
            .as_array()
            .ok_or_else(|| ManifestError::AuReplaces(value.clone()))?;
        listed.iter().map(Self::one_from_manifest).collect()
    }

    fn one_from_manifest(value: &Value) -> Result<Self, ManifestError> {
        let refused = || ManifestError::AuReplaces(value.clone());
        let code = |key: &str| value[key].as_str().map(str::to_owned);
        let format = match &value["format"] {
            Value::Null => AuReplacedFormat::Au,
            Value::String(format) if format == "au" => AuReplacedFormat::Au,
            Value::String(format) if format == "vst" => AuReplacedFormat::Vst,
            format => return Err(ManifestError::AuReplacesFormat(format.clone())),
        };
        let unit_type = code("type");
        if unit_type.is_none() && !value["type"].is_null() {
            return Err(refused());
        }
        if unit_type.is_none() && format == AuReplacedFormat::Vst {
            return Err(ManifestError::AuReplacesVstWithoutType);
        }
        let mut parameters: Vec<(u32, String)> = Vec::new();
        let given = match &value["parameters"] {
            Value::Null => None,
            given => Some(given.as_object().ok_or_else(refused)?),
        };
        for (number, id) in given.into_iter().flatten() {
            // `parse` alone also takes a plus sign.
            let parsed = number
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| number.parse::<u32>().ok())
                .flatten()
                .ok_or_else(|| ManifestError::AuParameterNumber(number.clone()))?;
            if parameters.iter().any(|(other, _)| *other == parsed) {
                return Err(ManifestError::AuParameterTwice(parsed));
            }
            parameters.push((parsed, id.as_str().ok_or_else(refused)?.to_owned()));
        }
        parameters.sort_unstable();
        Ok(Self {
            format,
            unit_type,
            subtype: code("subtype").ok_or_else(refused)?,
            manufacturer: code("manufacturer").ok_or_else(refused)?,
            parameters,
        })
    }
}

/// The kind of unit an AU is built as in place of the plugin's kind, from `[package.metadata.plugframe.au] kind`. Hosts
/// and their sessions know a unit by its type, so a kind is another only where the manifest says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuKind {
    /// An effect that gets no notes and MIDI: a MIDI-controlled effect's.
    Effect,
    /// A generator, as a tone or noise source is: an instrument's that takes no notes and MIDI.
    Generator,
}

impl AuKind {
    /// The kind's name in the manifest, which the glue's CMake build takes as `PF_AU_KIND`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            AuKind::Effect => "effect",
            AuKind::Generator => "generator",
        }
    }

    /// The one kind of unit, besides its own, a plugin of `kind` is built as.
    fn fitting(kind: Kind) -> Option<AuKind> {
        match kind {
            Kind::MidiControlledEffect => Some(AuKind::Effect),
            Kind::Instrument => Some(AuKind::Generator),
            Kind::Effect | Kind::MidiEffect => None,
        }
    }

    /// The kind of unit the manifest's `au.kind` names for a plugin of `kind`, `None` where it has none; an error for a
    /// value that does not fit the plugin.
    fn from_manifest(value: &Value, kind: Kind) -> Result<Option<AuKind>, ManifestError> {
        if value.is_null() {
            return Ok(None);
        }
        let fitting = AuKind::fitting(kind);
        if fitting.is_some_and(|fitting| value.as_str() == Some(fitting.name())) {
            return Ok(fitting);
        }
        Err(ManifestError::AuKind {
            plugin: kind.name(),
            fitting: fitting.map(AuKind::name),
            value: value.clone(),
        })
    }
}

/// The file the manifest's `au.icon` names, from the package's folder `directory`; `None` where it has none, and an
/// error for a value that is no text.
fn icon(value: &Value, directory: &Path) -> Result<Option<PathBuf>, ManifestError> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_str()
        .map(|icon| Some(directory.join(icon)))
        .ok_or_else(|| ManifestError::AuIcon(value.clone()))
}

/// The manifest's `[package.metadata.plugframe.aax]` `key`, whose value is `value`: `None` where it has none; an error
/// for a value other than `true` and `false`.
fn flag(value: &Value, key: &'static str) -> Result<Option<bool>, ManifestError> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_bool()
        .map(Some)
        .ok_or_else(|| ManifestError::AaxFlag {
            key,
            value: value.clone(),
        })
}

/// The text of the manifest's `[package.metadata.plugframe.aax]` `key`, whose value is `value`: `None` where it has none;
/// an error for a value that is no text, is empty or has a control character, as a line break.
fn line(value: &Value, key: &'static str) -> Result<Option<String>, ManifestError> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_str()
        .filter(|text| !text.is_empty() && !text.contains(char::is_control))
        .map(|text| Some(text.to_owned()))
        .ok_or_else(|| ManifestError::AaxText {
            key,
            value: value.clone(),
        })
}

/// The text `value`, the manifest's `[package.metadata.plugframe]` key `field`: `None` where it has none; an error for a
/// value that is no text.
fn text(value: &Value, field: &str) -> Result<Option<String>, ManifestError> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.clone())),
        _ => Err(ManifestError::NotText {
            field: field.to_owned(),
            value: value.clone(),
        }),
    }
}

/// The texts `value`, the manifest's `[package.metadata.plugframe]` key `field`: `None` where it has none; an error for a
/// value that is no list of texts.
fn texts(value: &Value, field: &str) -> Result<Option<Vec<String>>, ManifestError> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_array()
        .and_then(|texts| {
            texts
                .iter()
                .map(|text| text.as_str().map(str::to_owned))
                .collect()
        })
        .map(Some)
        .ok_or_else(|| ManifestError::NotTexts {
            field: field.to_owned(),
            value: value.clone(),
        })
}

/// The workspace's plugin package named `name`, or its one plugin package.
pub(crate) fn find(name: Option<&str>) -> Result<Package, Error> {
    let output = Command::new(cargo::program())
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .map_err(|error| MetadataError::NotRun(error.into()))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(MetadataError::Workspace(said).into());
    }
    let metadata: Value = serde_json::from_slice(&output.stdout).map_err(MetadataError::NotJson)?;
    read(&metadata, name)
}

/// The plugin package named `name` in `metadata`, as `cargo metadata` gives it, or its one plugin package.
fn read(metadata: &Value, name: Option<&str>) -> Result<Package, Error> {
    let given = |value: &Value| value.as_str().map(str::to_owned);
    let workspace_root = given(&metadata["workspace_root"]).ok_or(MetadataError::OtherFormat)?;
    let target_directory =
        given(&metadata["target_directory"]).ok_or(MetadataError::OtherFormat)?;
    let packages = metadata["packages"]
        .as_array()
        .ok_or(MetadataError::OtherFormat)?;
    let mut found = Vec::new();
    for package in packages {
        let Some(package_name) = given(&package["name"]) else {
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
                cdylib.then(|| given(&target["name"]))?
            })
        });
        let Some(library) = library else {
            continue;
        };
        let (Some(bundle_name), Some(bundle_id), Some(version)) = (
            text(&plugframe["name"], "name")?,
            text(&plugframe["bundle-id"], "bundle-id")?,
            given(&package["version"]),
        ) else {
            continue;
        };
        let kind = Kind::from_manifest(&plugframe["kind"])?;
        let directory = given(&package["manifest_path"])
            .map(PathBuf::from)
            .and_then(|manifest| manifest.parent().map(PathBuf::from))
            .unwrap_or_default();
        let au = &plugframe["au"];
        let au_kind = AuKind::from_manifest(&au["kind"], kind)?;
        let au_icon = icon(&au["icon"], &directory)?;
        let au = match (
            text(&au["subtype"], "au.subtype")?,
            text(&au["manufacturer"], "au.manufacturer")?,
            text(&au["vendor"], "au.vendor")?,
        ) {
            (Some(subtype), Some(manufacturer), Some(vendor)) => Some(Au {
                kind: au_kind,
                subtype,
                manufacturer,
                vendor,
                // Cargo has the description optional; the AU's names the plugin without one.
                description: given(&package["description"]).unwrap_or_else(|| bundle_name.clone()),
                replaces: AuReplaced::from_manifest(&au["replaces"])?,
                icon: au_icon,
            }),
            _ => None,
        };
        let aax = &plugframe["aax"];
        let field = |name: &str| text(&aax[name], &format!("aax.{name}"));
        let aax = match (
            field("manufacturer")?,
            field("product")?,
            field("vendor")?,
            field("category")?,
        ) {
            (Some(manufacturer), Some(product), Some(vendor), Some(category)) => {
                let effect_id = field("effect-id")?.unwrap_or_else(|| bundle_id.clone());
                Some(Aax {
                    layouts: aax["layouts"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(name, ids)| {
                            let id = |kind: &str| {
                                text(&ids[kind], &format!("aax.layouts.\"{name}\".{kind}"))
                            };
                            Ok(AaxLayout {
                                name: name.clone(),
                                insert: id("insert")?,
                                audiosuite: id("audiosuite")?,
                                replaces: AaxReplaced::from_manifest(
                                    &ids["replaces"],
                                    name,
                                    &manufacturer,
                                    &product,
                                )?,
                            })
                        })
                        .collect::<Result<_, ManifestError>>()?,
                    manufacturer,
                    product,
                    replaced: AAX_REPLACED
                        .into_iter()
                        .filter(|key| !aax[*key].is_null())
                        .collect(),
                    analysis: field("analysis")?,
                    analysis_required: flag(&aax["analysis-required"], "analysis-required")?
                        .unwrap_or_default(),
                    analysis_renders: !aax["analysis-renders"].is_null(),
                    vendor,
                    category,
                    analysis_effect_id: field("analysis-effect-id")?
                        .unwrap_or_else(|| format!("{effect_id}.analysis")),
                    effect_id,
                    short_names: texts(&aax["short-names"], "aax.short-names")?.unwrap_or_default(),
                    multi_mono: flag(&aax["multi-mono"], "multi-mono")?,
                    group_pages: flag(&aax["group-pages"], "group-pages")?.unwrap_or_default(),
                    disable_handles: flag(&aax["disable-handles"], "disable-handles")?
                        .unwrap_or_default(),
                    audiosuite: AaxAudioSuite::from_manifest(aax)?,
                    passes_audio: flag(&aax["passes-audio"], "passes-audio")?.unwrap_or_default(),
                    show_in_menus: flag(&aax["show-in-menus"], "show-in-menus")?.unwrap_or(true),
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
            formats: texts(&plugframe["formats"], "formats")?,
            copyright: text(&plugframe["copyright"], "copyright")?,
            resources: texts(&plugframe["resources"], "resources")?
                .unwrap_or_default()
                .iter()
                .map(|resource| directory.join(resource))
                .collect(),
            snapshots: module_info::snapshots(&plugframe["vst3"]["snapshots"], &directory)?,
            au,
            aax,
        });
    }
    let [package] = <[Package; 1]>::try_from(found).map_err(|found| {
        if found.is_empty() {
            ManifestError::NoPlugin
        } else {
            ManifestError::SeveralPlugins
        }
    })?;
    package.check_name()?;
    package.check_codes()?;
    Ok(package)
}

/// Windows recognizes a device even with a file extension or a superscript port number.
pub(crate) fn device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
        || ["COM", "LPT"].iter().any(|port| {
            stem.get(..3)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(port))
                && matches!(
                    stem.get(3..),
                    Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
                )
        })
}

/// Whether CMake would take `name`, the value of a variable, for something other than the text: a list at a semicolon, or
/// a reference to a variable, as `${name}`, `$ENV{name}` or `@name@`.
fn cmake_reads(name: &str) -> bool {
    let referred = |character: char| {
        character.is_ascii_alphanumeric() || ['/', '_', '.', '+', '-'].contains(&character)
    };
    let braces = name.split('$').skip(1).any(|after| {
        after
            .trim_start_matches(|character: char| character.is_ascii_alphabetic())
            .starts_with('{')
    });
    let pieces: Vec<&str> = name.split('@').collect();
    let between_ats = pieces
        .get(1..pieces.len() - 1)
        .unwrap_or_default()
        .iter()
        .any(|piece| !piece.is_empty() && piece.chars().all(referred));
    name.contains(';') || braces || between_ats
}

impl Package {
    /// The version the AU and the AAX plugin are built with: the package's numbers alone, without a pre-release or build
    /// metadata, which CMake's `project` does not take, as `1.2.3` of `1.2.3-beta.1`.
    ///
    /// # Errors
    ///
    /// An error for a version past what AU's and AAX's version numbers hold, a byte for the minor version and for the
    /// patch and two for the major version, which would run into the number beside it.
    pub(crate) fn glue_version(&self) -> Result<String, ManifestError> {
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
            _ => Err(ManifestError::Version(self.version.clone())),
        }
    }

    /// An error for a `name` that CMake, which builds the AU and the AAX plugin, would read as another.
    pub(crate) fn check_cmake_name(&self) -> Result<(), ManifestError> {
        if cmake_reads(&self.bundle_name) {
            return Err(ManifestError::NameCMakeReads(self.bundle_name.clone()));
        }
        Ok(())
    }

    /// An error for a `name` that is not one file name on every system the bundles are built on: the bundles' paths
    /// join it, so a separator or `..` would put a bundle, and the build's removal of an old one, outside
    /// `target/bundles`. A name Windows keeps for a device, with an extension or not, names the device, and one that
    /// starts with a dot hides the bundle on macOS, where hosts scanning for plugins pass it by.
    fn check_name(&self) -> Result<(), ManifestError> {
        let name = &self.bundle_name;
        let unfit = name.is_empty()
            || name.starts_with('.')
            || device_name(name)
            || name.ends_with(['.', ' '])
            || name.contains(|character: char| {
                character.is_control()
                    || ['/', '\\', '<', '>', ':', '"', '|', '?', '*'].contains(&character)
            });
        if unfit {
            return Err(ManifestError::Name(name.clone()));
        }
        Ok(())
    }

    /// An error naming the first of the AU's and AAX's codes that is not four ASCII characters, as the AU registry and
    /// Pro Tools take a code: a longer or shorter one would build into another code, or none; or that has a character
    /// the AAX build's C character literal or the AU's property list would take for another; or the first AAX plugin id,
    /// an insert's, an AudioSuite plugin's or the analysis plugin's, that another has too.
    fn check_codes(&self) -> Result<(), ManifestError> {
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
        let replaced = self.aax.iter().flat_map(|aax| {
            aax.layouts.iter().flat_map(|layout| {
                layout.replaces.iter().flat_map(|replaced| {
                    [
                        ("manufacturer", &replaced.manufacturer),
                        ("product", &replaced.product),
                        ("insert", &replaced.insert),
                    ]
                    .map(|(kind, code)| {
                        let field = format!("aax.layouts.\"{}\".replaces.{kind}", layout.name);
                        (field, code)
                    })
                })
            })
        });
        let au_replaced = self.au.iter().flat_map(|au| {
            au.replaces.iter().flat_map(|replaced| {
                [
                    ("type", replaced.unit_type.as_ref()),
                    ("subtype", Some(&replaced.subtype)),
                    ("manufacturer", Some(&replaced.manufacturer)),
                ]
                .into_iter()
                .filter_map(|(kind, code)| Some((format!("au.replaces.{kind}"), code?)))
            })
        });
        let codes: Vec<(String, &String)> =
            au.chain(aax).chain(replaced).chain(au_replaced).collect();
        if let Some((field, code)) = codes.iter().find(|(_, code)| {
            code.len() != 4
                || !code
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() || byte == b' ')
        }) {
            return Err(ManifestError::CodeNotFourCharacters {
                field: field.clone(),
                code: (*code).clone(),
            });
        }
        if let Some((field, code)) = codes
            .iter()
            .find(|(_, code)| code.contains(['\'', '\\', '&', '<', '>']))
        {
            return Err(ManifestError::CodeUnquotable {
                field: field.clone(),
                code: (*code).clone(),
            });
        }
        let plugins: Vec<&(String, &String)> = codes
            .iter()
            .filter(|(field, _)| {
                field == "aax.analysis"
                    || (field.ends_with(".insert") && !field.ends_with(".replaces.insert"))
                    || field.ends_with(".audiosuite")
            })
            .collect();
        for (index, (field, code)) in plugins.iter().enumerate() {
            if let Some((other, _)) = plugins[index + 1..].iter().find(|(_, other)| other == code) {
                return Err(ManifestError::PluginIdShared {
                    field: field.clone(),
                    other: other.clone(),
                    id: (*code).clone(),
                });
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
            snapshots: Vec::new(),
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
            "LPT²",
        ] {
            assert!(
                matches!(
                    read_named(name),
                    Err(Error::Manifest(ManifestError::Name(refused))) if refused == name
                ),
                "{name:?}"
            );
        }
    }

    #[test]
    fn a_value_of_another_type_than_the_key_s_is_refused_by_the_key() {
        let read_with = |table: &str, key: &str, value: Value| {
            let mut metadata = metadata("Plugin", None);
            let plugframe = &mut metadata["packages"][0]["metadata"]["plugframe"];
            plugframe["aax"] = serde_json::json!({
                "manufacturer": "Exmp", "product": "Plug", "vendor": "Example", "category": "effect",
                "layouts": { "stereo": { "insert": "Plg2" } },
            });
            let table = plugframe.pointer_mut(table).expect("the manifest has it");
            table[key] = value;
            read(&metadata, None)
        };
        for (table, key, field) in [
            ("", "name", "name"),
            ("", "bundle-id", "bundle-id"),
            ("", "copyright", "copyright"),
            ("/au", "subtype", "au.subtype"),
            ("/au", "vendor", "au.vendor"),
            ("/aax", "product", "aax.product"),
            ("/aax", "effect-id", "aax.effect-id"),
            ("/aax", "analysis", "aax.analysis"),
            (
                "/aax/layouts/stereo",
                "audiosuite",
                "aax.layouts.\"stereo\".audiosuite",
            ),
        ] {
            assert!(
                matches!(
                    read_with(table, key, Value::from(1234)),
                    Err(Error::Manifest(ManifestError::NotText { field: refused, .. })) if refused == field
                ),
                "{field}"
            );
        }
        for (table, key, field) in [
            ("", "formats", "formats"),
            ("", "resources", "resources"),
            ("/aax", "short-names", "aax.short-names"),
        ] {
            for value in [Value::from("clap"), serde_json::json!(["clap", 1])] {
                assert!(
                    matches!(
                        read_with(table, key, value),
                        Err(Error::Manifest(ManifestError::NotTexts { field: refused, .. })) if refused == field
                    ),
                    "{field}"
                );
            }
            assert!(
                read_with(table, key, serde_json::json!(["clap"])).is_ok(),
                "{field}"
            );
        }
    }

    #[test]
    fn a_name_cmake_reads_as_another_is_refused() {
        let check = |name: &str| {
            Package {
                bundle_name: name.to_owned(),
                ..package(None, None)
            }
            .check_cmake_name()
        };
        for name in [
            "Gain;Pro",
            "Gain ${x}",
            "Gain $ENV{HOME}",
            "@x@",
            "Gain @a.b@",
        ] {
            assert_eq!(
                check(name),
                Err(ManifestError::NameCMakeReads(name.to_owned()))
            );
        }
        for name in ["M@ster", "Me @ home @ last", "Gain {x}", "Ca$h", "OFF"] {
            assert_eq!(check(name), Ok(()), "{name:?}");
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
    fn the_older_plugins_an_au_replaces_are_read_with_their_parameters() {
        let read_replacing = |replaces: Value| {
            let mut metadata = metadata("Plugin", None);
            metadata["packages"][0]["metadata"]["plugframe"]["au"]["replaces"] = replaces;
            read(&metadata, None).map(|package| package.au.expect("the manifest has an au table"))
        };
        let older = |more: Value| {
            let mut older = serde_json::json!({ "subtype": "OldP", "manufacturer": "OldM" });
            for (key, value) in more.as_object().into_iter().flatten() {
                older[key] = value.clone();
            }
            serde_json::json!([older])
        };
        let Ok(au) = read_replacing(older(serde_json::json!({
            "parameters": { "10": "gain", "2": "bypass", "4294967295": "mix" },
        }))) else {
            panic!("the manifest is right");
        };
        let [replaced] = au.replaces.as_slice() else {
            panic!("the manifest lists one older plugin");
        };
        assert_eq!(replaced.format, AuReplacedFormat::Au);
        assert_eq!(replaced.unit_type, None);
        assert_eq!(
            replaced.parameters,
            [
                (2, "bypass".to_owned()),
                (10, "gain".to_owned()),
                (u32::MAX, "mix".to_owned())
            ]
        );
        assert!(
            read_replacing(older(
                serde_json::json!({ "format": "vst", "type": "aufx" })
            ))
            .is_ok()
        );
        let refused = |replaces| match read_replacing(replaces) {
            Err(Error::Manifest(error)) => error,
            _ => panic!("the manifest is wrong"),
        };
        assert_eq!(
            refused(older(serde_json::json!({ "format": "vst" }))),
            ManifestError::AuReplacesVstWithoutType
        );
        assert_eq!(
            refused(older(serde_json::json!({ "format": "vst3" }))),
            ManifestError::AuReplacesFormat("vst3".into())
        );
        for number in ["-1", "+1", "", "gain", "4294967296"] {
            assert_eq!(
                refused(older(
                    serde_json::json!({ "parameters": { number: "gain" } })
                )),
                ManifestError::AuParameterNumber(number.to_owned())
            );
        }
        assert_eq!(
            refused(older(
                serde_json::json!({ "parameters": { "1": "gain", "01": "mix" } })
            )),
            ManifestError::AuParameterTwice(1)
        );
        for wrong in [
            serde_json::json!({ "subtype": 1 }),
            serde_json::json!({ "type": 1 }),
            serde_json::json!({ "parameters": ["gain"] }),
            serde_json::json!({ "parameters": { "1": 2 } }),
        ] {
            assert!(matches!(
                refused(older(wrong)),
                ManifestError::AuReplaces(_)
            ));
        }
        assert_eq!(
            refused(older(serde_json::json!({ "subtype": "Old" }))),
            ManifestError::CodeNotFourCharacters {
                field: "au.replaces.subtype".to_owned(),
                code: "Old".to_owned(),
            }
        );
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
        // A minor version past a byte, a patch past one, and a major version past two.
        for past in ["1.256.0", "1.0.256", "65536.0.0"] {
            assert_eq!(version(past), Err(ManifestError::Version(past.to_owned())));
        }
    }

    fn au(subtype: &str) -> Au {
        Au {
            kind: None,
            subtype: subtype.to_owned(),
            manufacturer: "Exmp".to_owned(),
            vendor: "Example".to_owned(),
            description: "Plugin".to_owned(),
            replaces: Vec::new(),
            icon: None,
        }
    }

    /// Pro Tools' ids: an insert and an AudioSuite plugin for each of `layouts`' ids, and `analysis`.
    pub(crate) fn aax(layouts: &[(&str, &str)], analysis: Option<&str>) -> Aax {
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
                    replaces: Vec::new(),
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
            multi_mono: None,
            group_pages: false,
            disable_handles: false,
            audiosuite: AaxAudioSuite::default(),
            passes_audio: false,
            show_in_menus: true,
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
            Err(ManifestError::Kind(Value::from("synth")))
        );
        assert_eq!(
            Kind::from_manifest(&Value::from(2)),
            Err(ManifestError::Kind(Value::from(2)))
        );
    }

    #[test]
    fn the_unit_is_of_another_kind_only_where_the_manifest_names_the_one_that_fits_the_plugin() {
        for (kind, fitting) in [
            (Kind::Effect, None),
            (Kind::MidiControlledEffect, Some(AuKind::Effect)),
            (Kind::Instrument, Some(AuKind::Generator)),
            (Kind::MidiEffect, None),
        ] {
            assert_eq!(AuKind::from_manifest(&Value::Null, kind), Ok(None));
            for value in ["effect", "generator", "instrument", ""].map(Value::from) {
                let expected = match fitting {
                    Some(fitting) if value == fitting.name() => Ok(Some(fitting)),
                    _ => Err(ManifestError::AuKind {
                        plugin: kind.name(),
                        fitting: fitting.map(AuKind::name),
                        value: value.clone(),
                    }),
                };
                assert_eq!(
                    AuKind::from_manifest(&value, kind),
                    expected,
                    "{kind:?} {value}"
                );
            }
        }
    }

    #[test]
    fn the_au_s_icon_is_a_file_from_the_package_s_folder_or_none_and_no_value_but_a_text() {
        for (value, expected) in [
            (Value::Null, Ok(None)),
            (
                Value::from("assets/plugin.icns"),
                Ok(Some(PathBuf::from("/work/plugin/assets/plugin.icns"))),
            ),
            (Value::from(3), Err(ManifestError::AuIcon(Value::from(3)))),
        ] {
            assert_eq!(icon(&value, Path::new("/work/plugin")), expected, "{value}");
        }
    }

    #[test]
    fn a_flag_is_what_the_manifest_says_or_none_and_takes_no_value_but_true_and_false() {
        assert_eq!(flag(&Value::Null, "multi-mono"), Ok(None));
        assert_eq!(flag(&Value::from(true), "multi-mono"), Ok(Some(true)));
        assert_eq!(flag(&Value::from(false), "multi-mono"), Ok(Some(false)));
        assert_eq!(
            flag(&Value::from("no"), "multi-mono"),
            Err(ManifestError::AaxFlag {
                key: "multi-mono",
                value: Value::from("no"),
            })
        );
    }

    #[test]
    fn the_audiosuite_keys_are_switches_a_short_suffix_and_labels_of_one_line() {
        let read = |key: &str, value: Value| {
            AaxAudioSuite::from_manifest(&serde_json::json!({ key: value }))
                .map(|keys| (keys.flags, keys.clip_suffix, keys.render_label))
        };
        assert_eq!(
            read("preview", Value::from(false)),
            Ok((vec![("preview", false)], None, None))
        );
        assert_eq!(
            read("dither", Value::from("yes")),
            Err(ManifestError::AaxFlag {
                key: "dither",
                value: Value::from("yes"),
            })
        );
        // 31 bytes, and one more by a character of two.
        let longest = "s".repeat(31);
        assert_eq!(
            read("clip-suffix", Value::from(longest.as_str())),
            Ok((Vec::new(), Some(longest), None))
        );
        let longer = format!("{}é", "s".repeat(30));
        assert_eq!(
            read("clip-suffix", Value::from(longer.as_str())),
            Err(ManifestError::AaxClipSuffix(longer))
        );
        assert_eq!(
            read("render-label", Value::from("Repair")),
            Ok((Vec::new(), None, Some("Repair".to_owned())))
        );
        for value in [Value::from(""), Value::from("a\nb"), Value::from(3)] {
            assert_eq!(
                read("render-label", value.clone()),
                Err(ManifestError::AaxText {
                    key: "render-label",
                    value,
                })
            );
        }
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
            let unquotable = |field: &str| {
                Err(ManifestError::CodeUnquotable {
                    field: field.to_owned(),
                    code: code.to_owned(),
                })
            };
            assert_eq!(
                package(Some(au(code)), None).check_codes(),
                unquotable("au.subtype")
            );
            assert_eq!(
                package(None, Some(aax(&[(code, "Pl1a")], None))).check_codes(),
                unquotable("aax.layouts.\"layout 0\".insert")
            );
        }
        assert_eq!(
            package(Some(au("Plg")), None).check_codes(),
            Err(ManifestError::CodeNotFourCharacters {
                field: "au.subtype".to_owned(),
                code: "Plg".to_owned(),
            })
        );
    }

    #[test]
    fn an_older_insert_has_the_plugin_s_codes_where_it_gives_none_and_four_characters_each() {
        let read = |value: Value| AaxReplaced::from_manifest(&value, "stereo", "Exmp", "Plug");
        let replaced = |manufacturer: &str, product: &str, insert: &str| AaxReplaced {
            manufacturer: manufacturer.to_owned(),
            product: product.to_owned(),
            insert: insert.to_owned(),
        };
        assert_eq!(read(Value::Null), Ok(Vec::new()));
        assert_eq!(
            read(serde_json::json!([
                { "insert": "Old2" },
                { "manufacturer": "OldM", "product": "OldP", "insert": "OldI" },
            ])),
            Ok(vec![
                replaced("Exmp", "Plug", "Old2"),
                replaced("OldM", "OldP", "OldI"),
            ])
        );
        for value in [
            serde_json::json!("Old2"),
            serde_json::json!(["Old2"]),
            serde_json::json!([{ "product": "OldP" }]),
            serde_json::json!([{ "insert": "Old2", "product": 2 }]),
        ] {
            assert_eq!(
                read(value.clone()),
                Err(ManifestError::AaxReplaces {
                    layout: "stereo".to_owned(),
                    value,
                })
            );
        }
        let mut aax = aax(&[("Pl1i", "Pl1a")], None);
        // An older insert may have an id of the plugin's, under another product.
        aax.layouts[0].replaces = vec![replaced("OldM", "OldP", "Pl1i")];
        assert_eq!(package(None, Some(aax)).check_codes(), Ok(()));
    }

    #[test]
    fn an_older_insert_s_code_that_is_no_code_is_refused() {
        let mut aax = aax(&[("Pl1i", "Pl1a")], None);
        aax.layouts[0].replaces = vec![AaxReplaced {
            manufacturer: "OldM".to_owned(),
            product: "OldP".to_owned(),
            insert: "Old".to_owned(),
        }];
        assert_eq!(
            package(None, Some(aax)).check_codes(),
            Err(ManifestError::CodeNotFourCharacters {
                field: "aax.layouts.\"layout 0\".replaces.insert".to_owned(),
                code: "Old".to_owned(),
            })
        );
    }

    #[test]
    fn an_aax_plugin_id_another_has_too_is_refused() {
        for (layouts, analysis, field, other, id) in [
            (
                &[("Pl1i", "Pl1a"), ("Pl1i", "Pl2a")][..],
                None,
                "aax.layouts.\"layout 0\".insert",
                "aax.layouts.\"layout 1\".insert",
                "Pl1i",
            ),
            (
                &[("Pl1i", "Pl1i")][..],
                None,
                "aax.layouts.\"layout 0\".insert",
                "aax.layouts.\"layout 0\".audiosuite",
                "Pl1i",
            ),
            (
                &[("Pl1i", "Pl1a")][..],
                Some("Pl1a"),
                "aax.analysis",
                "aax.layouts.\"layout 0\".audiosuite",
                "Pl1a",
            ),
        ] {
            assert_eq!(
                package(None, Some(aax(layouts, analysis))).check_codes(),
                Err(ManifestError::PluginIdShared {
                    field: field.to_owned(),
                    other: other.to_owned(),
                    id: id.to_owned(),
                })
            );
        }
        // The manufacturer's and the product's codes are no plugin's ids.
        assert_eq!(
            package(None, Some(aax(&[("Exmp", "Plug")], None))).check_codes(),
            Ok(())
        );
    }
}
