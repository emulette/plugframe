//! The errors cargo-plugframe ends with: `Error`, of an error type for each part of the work.

use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::process::ExitStatus;

use serde_json::Value;

/// Why cargo-plugframe did not do what its arguments ask for.
#[derive(Debug)]
pub(crate) enum Error {
    /// The arguments are none the usage names.
    Arguments,
    HotReloadOnLinux,
    Metadata(MetadataError),
    Manifest(ManifestError),
    AaxManifest(AaxManifestError),
    Build(BuildError),
    #[cfg(target_os = "macos")]
    Au(AuError),
    Aax(AaxError),
    Validation(ValidationError),
    Snapshot(SnapshotError),
    Description(DescriptionError),
    Presets(PresetsError),
    /// The tools every build needs that `doctor` did not find.
    ToolsMissing(Vec<&'static str>),
    /// What a command found could not be printed.
    NotPrinted(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Arguments => f.write_str(crate::USAGE),
            Self::HotReloadOnLinux => f.write_str(
                "hot reload shells are built on macOS and Windows: build the bundle without --hot-reload",
            ),
            Self::Metadata(error) => error.fmt(f),
            Self::Manifest(error) => error.fmt(f),
            Self::AaxManifest(error) => error.fmt(f),
            Self::Build(error) => error.fmt(f),
            #[cfg(target_os = "macos")]
            Self::Au(error) => error.fmt(f),
            Self::Aax(error) => error.fmt(f),
            Self::Validation(error) => error.fmt(f),
            Self::Snapshot(error) => error.fmt(f),
            Self::Description(error) => error.fmt(f),
            Self::Presets(error) => error.fmt(f),
            Self::ToolsMissing(tools) => write!(
                f,
                "tools every build needs are missing: {}",
                tools.join(", ")
            ),
            Self::NotPrinted(error) => error.fmt(f),
        }
    }
}

impl StdError for Error {
    /// The source of the part's error, whose message is this one's.
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Arguments | Self::HotReloadOnLinux => None,
            Self::Metadata(error) => error.source(),
            Self::Manifest(error) => error.source(),
            Self::AaxManifest(error) => error.source(),
            Self::Build(error) => error.source(),
            #[cfg(target_os = "macos")]
            Self::Au(error) => error.source(),
            Self::Aax(error) => error.source(),
            Self::Validation(error) => error.source(),
            Self::Snapshot(error) => error.source(),
            Self::Description(error) => error.source(),
            Self::Presets(error) => error.source(),
            Self::ToolsMissing(_) => None,
            Self::NotPrinted(error) => error.source(),
        }
    }
}

impl From<MetadataError> for Error {
    fn from(error: MetadataError) -> Self {
        Self::Metadata(error)
    }
}

impl From<ManifestError> for Error {
    fn from(error: ManifestError) -> Self {
        Self::Manifest(error)
    }
}

impl From<AaxManifestError> for Error {
    fn from(error: AaxManifestError) -> Self {
        Self::AaxManifest(error)
    }
}

impl From<BuildError> for Error {
    fn from(error: BuildError) -> Self {
        Self::Build(error)
    }
}

#[cfg(target_os = "macos")]
impl From<AuError> for Error {
    fn from(error: AuError) -> Self {
        Self::Au(error)
    }
}

impl From<AaxError> for Error {
    fn from(error: AaxError) -> Self {
        Self::Aax(error)
    }
}

impl From<ValidationError> for Error {
    fn from(error: ValidationError) -> Self {
        Self::Validation(error)
    }
}

impl From<SnapshotError> for Error {
    fn from(error: SnapshotError) -> Self {
        Self::Snapshot(error)
    }
}

impl From<DescriptionError> for Error {
    fn from(error: DescriptionError) -> Self {
        Self::Description(error)
    }
}

/// Why a step that runs a command or writes files failed.
#[derive(Debug)]
pub(crate) enum StepError {
    /// The command did not start, or the system refused a file.
    System(io::Error),
    /// The command ran and did not succeed.
    Status(ExitStatus),
    /// Cargo ran and did not name the target it runs on.
    NoHost,
}

impl fmt::Display for StepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System(error) => error.fmt(f),
            Self::Status(status) => status.fmt(f),
            Self::NoHost => f.write_str("cargo -vV names no host"),
        }
    }
}

impl StdError for StepError {
    /// The source of the system's error, whose message is this one's.
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::System(error) => error.source(),
            Self::Status(_) | Self::NoHost => None,
        }
    }
}

impl From<io::Error> for StepError {
    fn from(error: io::Error) -> Self {
        Self::System(error)
    }
}

/// Why `cargo metadata` did not describe the workspace.
#[derive(Debug)]
pub(crate) enum MetadataError {
    NotRun(StepError),
    /// What cargo says of the workspace, which it does not read.
    Workspace(String),
    /// What cargo says of the workspace's dependencies, which it does not resolve.
    Dependencies(String),
    NotJson(serde_json::Error),
    /// JSON without what format version 1 has.
    OtherFormat,
}

impl fmt::Display for MetadataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRun(error) => write!(f, "cargo metadata runs: {error}"),
            Self::Workspace(said) => f.write_str(said),
            Self::Dependencies(said) => write!(f, "cargo metadata failed: {said}"),
            Self::NotJson(error) => {
                write!(
                    f,
                    "cargo metadata gives JSON of its format version 1: {error}"
                )
            }
            Self::OtherFormat => f.write_str("cargo metadata gives JSON of its format version 1"),
        }
    }
}

impl StdError for MetadataError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::NotRun(error) => Some(error),
            Self::NotJson(error) => Some(error),
            Self::Workspace(_) | Self::Dependencies(_) | Self::OtherFormat => None,
        }
    }
}

/// What the manifests' `[package.metadata.plugframe]` cannot have, but for the layouts and plugins of its `aax` table.
#[derive(Debug, PartialEq)]
pub(crate) enum ManifestError {
    NoPlugin,
    SeveralPlugins,
    /// `name`, which is no file name on every system.
    Name(String),
    /// `name`, which CMake reads as something else than the text.
    NameCMakeReads(String),
    /// `name`, which the AAX SDK's build on macOS breaks on.
    NameAaxSdk(String),
    Kind(Value),
    /// The `au` table's `kind`, for a plugin of the kind `plugin`: `fitting` is the one it can have.
    AuKind {
        plugin: &'static str,
        fitting: Option<&'static str>,
        value: Value,
    },
    Format(String),
    /// `formats` names none, where a command has to work on them.
    NoFormats,
    /// The value of the key `field`, which is a text.
    NotText {
        field: String,
        value: Value,
    },
    /// The value of the key `field`, which is a list of texts.
    NotTexts {
        field: String,
        value: Value,
    },
    /// The package's version, past what an AU's and an AAX plugin's holds.
    Version(String),
    CodeNotFourCharacters {
        field: String,
        code: String,
    },
    CodeUnquotable {
        field: String,
        code: String,
    },
    PluginIdShared {
        field: String,
        other: String,
        id: String,
    },
    #[cfg(target_os = "macos")]
    NoAu,
    NoAax,
    /// The value of the `aax` table's `key`, which is a flag.
    AaxFlag {
        key: &'static str,
        value: Value,
    },
    /// The value of the `aax` table's `key`, which is a text.
    AaxText {
        key: &'static str,
        value: Value,
    },
    AaxClipSuffix(String),
    AaxCategory(String),
    /// The `replaces` of the layout, which is no list of older inserts.
    AaxReplaces {
        layout: String,
        value: Value,
    },
    /// The AU's `replaces`, or one of its tables, which is no older plugin.
    AuReplaces(Value),
    /// The `format` of an older plugin the AU replaces, which is neither `au` nor `vst`.
    AuReplacesFormat(Value),
    AuReplacesVstWithoutType,
    /// A key of an older plugin's `parameters` that is no parameter's number.
    AuParameterNumber(String),
    AuParameterTwice(u32),
    /// The value of the `au` table's `icon`, which is no text.
    AuIcon(Value),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPlugin => f.write_str(
                "no plugin package: name one with -p, whose library is a cdylib and whose manifest has [package.metadata.plugframe] with name and bundle-id",
            ),
            Self::SeveralPlugins => {
                f.write_str("the workspace has more than one plugin package: name one with -p")
            }
            Self::Name(name) => write!(
                f,
                "[package.metadata.plugframe] name is not a file name the bundles can have: give one without / \\ < > : \" | ? * or control characters, not starting with a dot or ending in a dot or a space, and not a name Windows keeps for a device, as CON, NUL or COM1: name = {name:?}"
            ),
            Self::NameCMakeReads(name) => write!(
                f,
                "[package.metadata.plugframe] name is one that CMake, which builds the AU and the AAX plugin, reads as something else: give one without ;, ${{...}} or @...@: name = {name:?}"
            ),
            Self::NameAaxSdk(name) => write!(
                f,
                "[package.metadata.plugframe] name has a character the AAX SDK's build on macOS breaks on: give one without & ' ( ) $ or `: name = {name:?}"
            ),
            Self::Kind(value) => write!(
                f,
                "[package.metadata.plugframe] kind is none of effect, midi-controlled-effect, instrument and midi-effect: {value}"
            ),
            Self::AuKind {
                plugin,
                fitting: Some(fitting),
                value,
            } => write!(
                f,
                "[package.metadata.plugframe.au] kind can only be {fitting:?} for a plugin of the kind {plugin}, or left out: {value}"
            ),
            Self::AuKind {
                plugin,
                fitting: None,
                value,
            } => write!(
                f,
                "[package.metadata.plugframe.au] kind is for a plugin of the kind midi-controlled-effect, as \"effect\", or instrument, as \"generator\": leave it out for the kind {plugin}: {value}"
            ),
            Self::Format(name) => write!(
                f,
                "[package.metadata.plugframe] formats names a format other than vst3 and clap: {name:?}"
            ),
            Self::NoFormats => f.write_str(
                "[package.metadata.plugframe] formats names no format: name vst3, clap or both, or leave the key out for both",
            ),
            Self::NotText { field, value } => write!(
                f,
                "a value in [package.metadata.plugframe] is no text, which is quoted: {field} = {value}"
            ),
            Self::NotTexts { field, value } => write!(
                f,
                "a value in [package.metadata.plugframe] is no list of texts, as [\"<text>\"]: {field} = {value}"
            ),
            Self::Version(version) => write!(
                f,
                "the package's version is past what an AU's and an AAX plugin's version holds: a major version up to 65535, and a minor version and a patch up to 255 each: {version}"
            ),
            Self::CodeNotFourCharacters { field, code } => write!(
                f,
                "a code in [package.metadata.plugframe] is not four ASCII characters: {field} = {code:?}"
            ),
            Self::CodeUnquotable { field, code } => write!(
                f,
                "a code in [package.metadata.plugframe] has ', \\, &, < or >, which the AAX build would take for another code and which breaks the AU's property list: {field} = {code:?}"
            ),
            Self::PluginIdShared { field, other, id } => write!(
                f,
                "two of the insert, audiosuite and analysis ids in [package.metadata.plugframe.aax] are the same: Pro Tools takes each for a plugin of its own: {field} and {other} = {id:?}"
            ),
            #[cfg(target_os = "macos")]
            Self::NoAu => f.write_str(
                "the package's [package.metadata.plugframe.au] names no subtype, manufacturer and vendor",
            ),
            Self::AaxReplaces { layout, value } => write!(
                f,
                "replaces of a layout in [package.metadata.plugframe.aax.layouts] is no list of older inserts, as [{{ manufacturer = \"<code>\", product = \"<code>\", insert = \"<id>\" }}], the first two the plugin's own where left out: {layout:?}: {value}"
            ),
            Self::AuReplaces(value) => write!(
                f,
                "[[package.metadata.plugframe.au.replaces]] gives no older plugin, whose subtype, manufacturer and type are codes, and whose parameters are a table of their numbers to ids: {value}"
            ),
            Self::AuReplacesFormat(value) => write!(
                f,
                "the format in [[package.metadata.plugframe.au.replaces]] is neither \"au\" nor \"vst\": {value}"
            ),
            Self::AuReplacesVstWithoutType => f.write_str(
                "a VST2 plugin in [[package.metadata.plugframe.au.replaces]] needs a type",
            ),
            Self::AuParameterNumber(number) => write!(
                f,
                "parameters in [[package.metadata.plugframe.au.replaces]] has a key that is no parameter's number, from 0 to {}: {number:?}",
                u32::MAX
            ),
            Self::AuParameterTwice(number) => write!(
                f,
                "parameters in [[package.metadata.plugframe.au.replaces]] gives a parameter's number twice: {number}"
            ),
            Self::NoAax => f.write_str(
                "the package's [package.metadata.plugframe.aax] names no manufacturer, product, vendor and category",
            ),
            Self::AaxFlag { key, value } => write!(
                f,
                "[package.metadata.plugframe.aax] {key} is neither true nor false: {value}"
            ),
            Self::AaxText { key, value } => write!(
                f,
                "[package.metadata.plugframe.aax] {key} is no text of one line: {value}"
            ),
            Self::AaxClipSuffix(suffix) => write!(
                f,
                "[package.metadata.plugframe.aax] clip-suffix is longer than 31 bytes: {suffix:?}"
            ),
            Self::AaxCategory(name) => write!(
                f,
                "aax.category is none of effect, eq, dynamics, pitch-shift, reverb, delay, modulation, harmonic, noise-reduction, dither, sound-field, sw-generators, hw-generators and midi-effect: {name:?}"
            ),
            Self::AuIcon(value) => write!(
                f,
                "[package.metadata.plugframe.au] icon is not the path of a file, as \"assets/plugin.icns\": {value}"
            ),
        }
    }
}

impl StdError for ManifestError {}

/// What the layouts and the AudioSuite plugins of the manifest's `[package.metadata.plugframe.aax]` cannot be.
#[derive(Debug, PartialEq)]
pub(crate) enum AaxManifestError {
    /// The keys the layouts replaced that the manifest still has.
    KeysReplaced(Vec<&'static str>),
    NoLayouts,
    /// A name of no layout and no pair.
    LayoutUnknown(String),
    /// The layout without an insert's id.
    NoInsert(String),
    /// Some layouts have a processing AudioSuite plugin's id, and some none.
    AudioSuiteHalf,
    /// The pair with an AudioSuite plugin's id.
    PairAudioSuite(String),
    PairNotEffect,
    AudioSuiteNotEffect,
    AnalysisRendersRemoved,
    AnalysisWithAudioSuite,
    HandlesWithoutAudioSuite,
    RequiredWithoutAnalysis,
    /// The key for the plugin's AudioSuite plugin, which it has not.
    KeyWithoutAudioSuite(&'static str),
    AnalyzeLabelWithoutAnalysis,
    PreviewWithoutRequired,
    PreviewTurnedOff,
    PassesAudioNotIn,
    PassesAudioWithAudioSuite,
    PassesAudioWithPair,
    /// The layout that lists one of the plugin's own ids among the older inserts, and the ids.
    ReplacesItself(String, [String; 3]),
    /// The second layout that lists an older insert, or the one that lists it twice, and its ids.
    ReplacedTwice(String, [String; 3]),
}

impl fmt::Display for AaxManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeysReplaced(keys) => write!(
                f,
                "[package.metadata.plugframe.aax.layouts] replaced these keys of [package.metadata.plugframe.aax]: give each layout's ids there, as mono = {{ insert = \"<mono id>\", audiosuite = \"<audiosuite-mono id>\" }}, and remove the keys: {}",
                keys.join(", ")
            ),
            Self::NoLayouts => f.write_str(
                "[package.metadata.plugframe.aax.layouts] gives no layout's ids: give the ids of each of the plugin's LAYOUTS, as stereo = { insert = \"<id>\" }",
            ),
            Self::LayoutUnknown(name) => write!(
                f,
                "[package.metadata.plugframe.aax.layouts] names a layout other than mono, stereo, lcr, quad, \"5.0\", \"5.1\", \"7.0\", \"7.1\", \"5.1.2\", \"5.1.4\", \"7.1.2\", \"7.1.4\", \"9.1.6\", \"7.0.2\", \"7.1.6\", lcrs, \"6.0\", \"6.1\", \"7.0_sdds\", \"7.1_sdds\", \"5.0.2\", \"5.0.4\", \"7.0.4\", \"7.0.6\", \"9.0.4\", \"9.1.4\", \"9.0.6\", ambisonics1, ambisonics2, ambisonics3, ambisonics4, ambisonics5, ambisonics6 and ambisonics7, or a pair of two of them, input first, as \"mono-stereo\", the numbered ones and the pairs quoted, as TOML reads 5.1 unquoted as a table 5 with a key 1: {name:?}"
            ),
            Self::NoInsert(name) => write!(
                f,
                "[package.metadata.plugframe.aax.layouts] gives a layout no insert id: {name:?}"
            ),
            Self::AudioSuiteHalf => f.write_str(
                "give each layout in [package.metadata.plugframe.aax.layouts] but the pairs an audiosuite id for a processing AudioSuite plugin, or none",
            ),
            Self::PairAudioSuite(name) => write!(
                f,
                "a pair in [package.metadata.plugframe.aax.layouts] is an insert only, with no AudioSuite plugin: give it no audiosuite id: {name:?}"
            ),
            Self::PairNotEffect => f.write_str(
                "an instrument or a MIDI effect has no pair of another input than its output: give [package.metadata.plugframe.aax.layouts] only layouts",
            ),
            Self::AudioSuiteNotEffect => f.write_str(
                "an instrument or a MIDI effect has no AudioSuite plugin, which processes clips of audio: give the layouts in [package.metadata.plugframe.aax.layouts] no audiosuite ids, and the plugin no aax.analysis",
            ),
            Self::AnalysisRendersRemoved => f.write_str(
                "aax.analysis-renders is gone: an analysis AudioSuite plugin always renders through the processing, as the plugin's one AudioSuite plugin; remove the key",
            ),
            Self::AnalysisWithAudioSuite => f.write_str(
                "the analysis AudioSuite plugin (aax.analysis) is the plugin's one AudioSuite plugin, which renders through the processing too: give no layout an audiosuite id",
            ),
            Self::HandlesWithoutAudioSuite => f.write_str(
                "disable-handles turns off the processing AudioSuite plugin's handles, and the plugin has none: give its layouts audiosuite ids, or leave the key out (the analysis AudioSuite plugin renders without handles already)",
            ),
            Self::RequiredWithoutAnalysis => f.write_str(
                "analysis-required has Pro Tools run the analysis AudioSuite plugin's analysis before each render, and the plugin has none: give it an analysis id, or leave the key out",
            ),
            Self::KeyWithoutAudioSuite(key) => write!(
                f,
                "[package.metadata.plugframe.aax] {key} is for the plugin's AudioSuite plugin, and the plugin has none: give its layouts audiosuite ids or the plugin an analysis id, or leave the key out"
            ),
            Self::AnalyzeLabelWithoutAnalysis => f.write_str(
                "analyze-label names the analysis AudioSuite plugin's Analyze button, and the plugin has none: give it an analysis id, or leave the key out",
            ),
            Self::PreviewWithoutRequired => f.write_str(
                "preview-without-analysis has Pro Tools preview without the analysis it runs before each render, and it runs none: set analysis-required = true, or leave the key out",
            ),
            Self::PreviewTurnedOff => f.write_str(
                "preview-without-analysis asks for a preview and preview = false for none: leave one of the keys out",
            ),
            Self::PassesAudioNotIn => f.write_str(
                "passes-audio says the plugin's output is its input, and an instrument has none: leave the key out",
            ),
            Self::PassesAudioWithAudioSuite => f.write_str(
                "passes-audio says the plugin's output is its input, which leaves its AudioSuite plugin nothing to render: leave the key out, or the audiosuite and analysis ids",
            ),
            Self::PassesAudioWithPair => f.write_str(
                "passes-audio says the plugin's output is its input, which it is not in a pair of two layouts: leave the key out, or the pairs in [package.metadata.plugframe.aax.layouts]",
            ),
            Self::ReplacesItself(layout, ids) => write!(
                f,
                "replaces of a layout in [package.metadata.plugframe.aax.layouts] lists the ids of an older plugin's insert, and these are the plugin's own: {layout:?}: {}",
                ids.join(", ")
            ),
            Self::ReplacedTwice(layout, ids) => write!(
                f,
                "an older insert becomes one of the plugin's, and replaces in [package.metadata.plugframe.aax.layouts] lists it twice: {layout:?}: {}",
                ids.join(", ")
            ),
        }
    }
}

impl StdError for AaxManifestError {}

/// What the manifest's `[package.metadata.plugframe.vst3.snapshots]` cannot have.
#[derive(Debug)]
pub(crate) enum SnapshotError {
    /// The value, which is no table.
    NoTable(Value),
    /// A key that is no scale.
    Scale(String),
    /// The second key of one scale.
    ScaleTwice(String),
    /// The value of the key `scale`, which names no file.
    NoFile {
        scale: String,
        value: Value,
    },
    Unread {
        file: PathBuf,
        error: io::Error,
    },
    NotPng(PathBuf),
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const TABLE: &str = "[package.metadata.plugframe.vst3.snapshots]";
        match self {
            Self::NoTable(value) => write!(
                f,
                "{TABLE} is no table of a PNG file for each scale, as 1 = \"images/editor.png\": {value}"
            ),
            Self::Scale(key) => write!(
                f,
                "a key of {TABLE} is no scale of a picture, a number above 0 as 1 or \"2.0\": {key:?}"
            ),
            Self::ScaleTwice(key) => write!(f, "{TABLE} gives two pictures of one scale: {key:?}"),
            Self::NoFile { scale, value } => write!(
                f,
                "{TABLE} names no file for a scale, which is quoted where it has a point, as \"2.0\" = \"images/editor@2x.png\": {scale:?} = {value}"
            ),
            Self::Unread { file, error } => write!(
                f,
                "a picture {TABLE} names could not be read: {}: {error}",
                file.display()
            ),
            Self::NotPng(file) => {
                write!(
                    f,
                    "a picture {TABLE} names is no PNG file: {}",
                    file.display()
                )
            }
        }
    }
}

impl StdError for SnapshotError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Unread { error, .. } => Some(error),
            Self::NoTable(_)
            | Self::Scale(_)
            | Self::ScaleTwice(_)
            | Self::NoFile { .. }
            | Self::NotPng(_) => None,
        }
    }
}

impl From<PresetsError> for Error {
    fn from(error: PresetsError) -> Self {
        Self::Presets(error)
    }
}

/// Why the factory presets were not written as files.
#[derive(Debug)]
pub(crate) enum PresetsError {
    /// The package makes no plugin whose hosts keep presets in files.
    NoFormat,
    NoPresets,
    /// The preset of the name, which the plugin does not take.
    NotApplied(String),
    /// Two presets whose names make one `file`'s.
    SameFile {
        one: String,
        other: String,
        file: String,
    },
    NotWritten {
        path: PathBuf,
        error: io::Error,
    },
}

impl fmt::Display for PresetsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoFormat if cfg!(target_os = "macos") => f.write_str(
                "the package makes no VST3 and no AU, the formats whose presets are files: name vst3 in [package.metadata.plugframe] formats, or add [package.metadata.plugframe.au]",
            ),
            Self::NoFormat => f.write_str(
                "the package makes no VST3, the format whose presets are files here: name vst3 in [package.metadata.plugframe] formats",
            ),
            Self::NoPresets => {
                f.write_str("the plugin has no factory presets: list them in its Plugin::PRESETS")
            }
            Self::NotApplied(name) => write!(
                f,
                "the plugin does not take its factory preset {name:?}: its check_state refuses the bytes its preset_state gives, as its log says"
            ),
            Self::SameFile { one, other, file } => write!(
                f,
                "the factory presets {one:?} and {other:?} would have one file, {file:?}: give one another name"
            ),
            Self::NotWritten { path, error } => write!(
                f,
                "the presets' files could not be written: {}: {error}",
                path.display()
            ),
        }
    }
}

impl StdError for PresetsError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::NotWritten { error, .. } => Some(error),
            Self::NoFormat | Self::NoPresets | Self::NotApplied(_) | Self::SameFile { .. } => None,
        }
    }
}

/// Why the package's library did not say what the plugin in it is.
#[derive(Debug)]
pub(crate) enum DescriptionError {
    /// The library did not open, for what the system `said`.
    NotOpened {
        library: PathBuf,
        said: String,
    },
    /// The library exports no VST3 factory, or gives none.
    NoFactory(PathBuf),
    /// The library's plugframe crate `by`, of an earlier version, does not describe the plugin.
    NotDescribed {
        library: PathBuf,
        by: &'static str,
    },
    NotJson(serde_json::Error),
}

impl fmt::Display for DescriptionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOpened { library, said } => write!(
                f,
                "the plugin's library does not open on this machine: {}: {said}",
                library.display()
            ),
            Self::NoFactory(library) => write!(
                f,
                "the plugin's library has no VST3 factory, without which no host loads it: export it with plugframe_vst3::export!, or leave vst3 out of the manifest's formats: {}",
                library.display()
            ),
            Self::NotDescribed { library, by } => write!(
                f,
                "the plugin's library does not say what it holds: build it with {by} 0.4.0 or later: {}",
                library.display()
            ),
            Self::NotJson(error) => {
                write!(
                    f,
                    "the plugin's library describes the plugin in no JSON: {error}"
                )
            }
        }
    }
}

impl StdError for DescriptionError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::NotJson(error) => Some(error),
            Self::NotOpened { .. } | Self::NoFactory(_) | Self::NotDescribed { .. } => None,
        }
    }
}

/// Why the package's library or a bundle of it was not built, in what the formats share.
#[derive(Debug)]
pub(crate) enum BuildError {
    Cargo(StepError),
    /// The workspace whose sources' folders were not told.
    Metadata(MetadataError),
    /// The crate that asks cargo for the flags it gives rustc.
    FlagsNotAsked {
        folder: PathBuf,
        error: io::Error,
    },
    /// The file cargo did not build, for a crate type the library does not name.
    NoLibrary(String),
    /// The dynamic library cargo did not build beside the static one.
    NoDynamicLibrary(PathBuf),
    NoGlue,
    /// The adapter crate the package does not depend on.
    NoAdapter(&'static str),
    ShellNotWritten {
        folder: PathBuf,
        error: io::Error,
    },
    StaleBuildNotRemoved(io::Error),
    BundleNotWritten {
        bundle: PathBuf,
        error: io::Error,
    },
    /// What an earlier build left of the bundle stayed.
    OldBundleNotRemoved(io::Error),
    /// The new output is in place, and the one it replaced stayed in `folder`: told in a note.
    ReplacedNotRemoved {
        folder: PathBuf,
        error: io::Error,
    },
    ResourceNotCopied {
        resource: PathBuf,
        error: io::Error,
    },
    /// The VST3 bundle's `moduleinfo.json`, or a picture it lists.
    ModuleInfoNotWritten {
        file: PathBuf,
        error: io::Error,
    },
    /// The symbols of a release build, which a crash report is read by.
    #[cfg(windows)]
    SymbolsNotKept {
        file: PathBuf,
        error: io::Error,
    },
    /// The version resource of a bundle's binary.
    #[cfg(windows)]
    VersionNotWritten {
        binary: PathBuf,
        error: io::Error,
    },
    #[cfg(target_os = "macos")]
    LibraryNotNamed(StepError),
    /// On Linux, told in a note.
    #[cfg(unix)]
    NotStripped(StepError),
    #[cfg(target_os = "macos")]
    NotSigned(StepError),
}

/// Why a file was not added to a bundle's resources. Each is made anew, so one that exists is another file of the same
/// name, which the system's message does not say.
fn not_added(error: &io::Error) -> String {
    if error.kind() == io::ErrorKind::AlreadyExists {
        "another file in the bundle has the same name: rename one of them".to_owned()
    } else {
        error.to_string()
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cargo(error) => write!(f, "cargo build failed: {error}"),
            Self::Metadata(error) => error.fmt(f),
            Self::FlagsNotAsked { folder, error } => write!(
                f,
                "the crate that asks cargo for its rustflags could not be written in the target folder: {}: {error}",
                folder.display()
            ),
            Self::NoLibrary(name) => write!(
                f,
                "cargo built the package without the library its crate types name: make it a cdylib and a staticlib: {name}"
            ),
            Self::NoDynamicLibrary(library) => write!(
                f,
                "cargo built the package without its dynamic library, which a hot reload shell loads and the presets are asked of: make it a cdylib besides: {}",
                library.display()
            ),
            Self::NoGlue => f.write_str(
                "the package does not depend on plugframe-glue, whose C++ the AU and the AAX plugin are built from",
            ),
            Self::NoAdapter(name) => write!(
                f,
                "the package does not depend on the adapter crate a hot reload shell of its formats builds against: {name}"
            ),
            Self::ShellNotWritten { folder, error } => write!(
                f,
                "the hot reload shell's crate could not be written in the target folder: {}: {error}",
                folder.display()
            ),
            Self::StaleBuildNotRemoved(error) => write!(
                f,
                "the CMake build folder, configured from another plugframe-glue or in another place, could not be removed: {error}"
            ),
            Self::BundleNotWritten { bundle, error } => write!(
                f,
                "the bundle could not be written: {}: {error}",
                bundle.display()
            ),
            Self::OldBundleNotRemoved(error) => {
                write!(f, "the bundle could not be written: {error}")
            }
            Self::ReplacedNotRemoved { folder, error } => write!(
                f,
                "what was built before could not be removed, as while a host has it open, and the next build removes it: {}: {error}",
                folder.display()
            ),
            Self::ResourceNotCopied { resource, error } => write!(
                f,
                "a file [package.metadata.plugframe] resources names could not be copied into the bundle: {}: {}",
                resource.display(),
                not_added(error)
            ),
            Self::ModuleInfoNotWritten { file, error } => write!(
                f,
                "what hosts read of the VST3 bundle without loading it could not be written: {}: {}",
                file.display(),
                not_added(error)
            ),
            #[cfg(windows)]
            Self::SymbolsNotKept { file, error } => write!(
                f,
                "the symbols to read a crash report by could not be kept: {}: {error}",
                file.display()
            ),
            #[cfg(windows)]
            Self::VersionNotWritten { binary, error } => write!(
                f,
                "the name and the version Windows shows could not be written into the bundle's binary: {}: {error}",
                binary.display()
            ),
            #[cfg(target_os = "macos")]
            Self::LibraryNotNamed(error) => write!(
                f,
                "install_name_tool did not name the bundle's dynamic library: {error}"
            ),
            #[cfg(unix)]
            Self::NotStripped(error) => write!(
                f,
                "strip did not take the local symbols out of the bundle's binary: {error}"
            ),
            #[cfg(target_os = "macos")]
            Self::NotSigned(error) => write!(f, "codesign did not sign the bundle: {error}"),
        }
    }
}

impl StdError for BuildError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Cargo(error) => Some(error),
            // The message is the error's own.
            Self::Metadata(error) => error.source(),
            #[cfg(target_os = "macos")]
            Self::LibraryNotNamed(error) | Self::NotSigned(error) => Some(error),
            #[cfg(unix)]
            Self::NotStripped(error) => Some(error),
            #[cfg(windows)]
            Self::SymbolsNotKept { error, .. } | Self::VersionNotWritten { error, .. } => {
                Some(error)
            }
            Self::FlagsNotAsked { error, .. }
            | Self::ShellNotWritten { error, .. }
            | Self::StaleBuildNotRemoved(error)
            | Self::BundleNotWritten { error, .. }
            | Self::OldBundleNotRemoved(error)
            | Self::ReplacedNotRemoved { error, .. }
            | Self::ResourceNotCopied { error, .. }
            | Self::ModuleInfoNotWritten { error, .. } => Some(error),
            Self::NoLibrary(_) | Self::NoDynamicLibrary(_) | Self::NoGlue | Self::NoAdapter(_) => {
                None
            }
        }
    }
}

/// Why the AU was not built, or the copy of it to validate not installed or not taken by auval.
#[cfg(target_os = "macos")]
#[derive(Debug)]
pub(crate) enum AuError {
    /// The manifest lists the unit's own codes among the older plugins': type, subtype and manufacturer.
    ReplacesItself([String; 3]),
    /// The codes of an older plugin the manifest lists twice.
    ReplacedTwice([String; 3]),
    CMake(StepError),
    NotBuilt,
    /// `HOME` names no home folder to install the copy in.
    NoHome,
    NotInstalled(StepError),
    NotRecoded(StepError),
    /// The copy whose making failed with `error` stayed, as `removal` says.
    CopyLeft {
        error: Box<Error>,
        copy: PathBuf,
        removal: io::Error,
    },
    /// The copy the validators ran on stayed: told in a note.
    ValidatedLeft {
        copy: PathBuf,
        error: io::Error,
    },
    AuvalNotRun(StepError),
    /// auval ran to its end and did not pass the AU.
    Auval,
    /// What auval says could not be printed.
    NotPrinted(io::Error),
    IconNotRead {
        icon: PathBuf,
        error: io::Error,
    },
    /// The file that is not an icon file.
    NotIcon(PathBuf),
    IconNotCopied {
        icon: PathBuf,
        error: io::Error,
    },
}

#[cfg(target_os = "macos")]
impl fmt::Display for AuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReplacesItself(codes) => write!(
                f,
                "[[package.metadata.plugframe.au.replaces]] lists the codes of an older plugin, and these are the unit's own: {}",
                codes.join(", ")
            ),
            Self::ReplacedTwice(codes) => write!(
                f,
                "[[package.metadata.plugframe.au.replaces]] lists an older plugin twice: {}",
                codes.join(", ")
            ),
            Self::CMake(error) => write!(f, "CMake did not build the AU: {error}"),
            Self::NotBuilt => f.write_str("the AU is not built; run cargo plugframe au first"),
            Self::NoHome => {
                f.write_str("the AU could not be installed in ~/Library/Audio/Plug-Ins/Components")
            }
            Self::NotInstalled(error) => write!(
                f,
                "the AU could not be installed in ~/Library/Audio/Plug-Ins/Components: {error}"
            ),
            Self::NotRecoded(error) => write!(
                f,
                "the copy of the AU to validate could not be given the validation's codes: {error}"
            ),
            Self::CopyLeft {
                error,
                copy,
                removal,
            } => write!(
                f,
                "{error}; the copy validated could not be removed, and hosts may find it in place of the release: remove it: {}: {removal}",
                copy.display()
            ),
            Self::ValidatedLeft { copy, error } => write!(
                f,
                "the copy of the AU validated could not be removed, and hosts list it beside the plugin: remove it: {}: {error}",
                copy.display()
            ),
            Self::AuvalNotRun(error) => write!(f, "the AU failed auval: {error}"),
            Self::Auval => f.write_str("the AU failed auval"),
            Self::NotPrinted(error) => error.fmt(f),
            Self::IconNotRead { icon, error } => write!(
                f,
                "the file [package.metadata.plugframe.au] icon names could not be read: {}: {error}",
                icon.display()
            ),
            Self::NotIcon(icon) => write!(
                f,
                "the file [package.metadata.plugframe.au] icon names is not an icon file: make an .icns of a picture with iconutil: {}",
                icon.display()
            ),
            Self::IconNotCopied { icon, error } => write!(
                f,
                "the file [package.metadata.plugframe.au] icon names could not be copied into the bundle: {}: {}",
                icon.display(),
                not_added(error)
            ),
        }
    }
}

#[cfg(target_os = "macos")]
impl StdError for AuError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::CMake(error)
            | Self::NotInstalled(error)
            | Self::NotRecoded(error)
            | Self::AuvalNotRun(error) => Some(error),
            Self::CopyLeft { error, .. } => Some(error),
            Self::NotPrinted(error) => error.source(),
            Self::ValidatedLeft { error, .. } => Some(error),
            Self::IconNotRead { error, .. } | Self::IconNotCopied { error, .. } => Some(error),
            Self::ReplacesItself(_)
            | Self::ReplacedTwice(_)
            | Self::NotBuilt
            | Self::NoHome
            | Self::Auval
            | Self::NotIcon(_) => None,
        }
    }
}

/// Why the AAX plugin was not built.
#[derive(Debug)]
pub(crate) enum AaxError {
    OnLinux,
    /// Neither the arguments nor the environment name the SDK's folder.
    NoSdk,
    /// The folder named, which does not hold the SDK.
    NotSdk(PathBuf),
    /// The target folder, whose path the build on macOS breaks on.
    FolderUnfit(PathBuf),
    CMake(StepError),
    /// The property list's text of the version and the copyright could not be written.
    #[cfg(target_os = "macos")]
    InformationNotSet(io::Error),
    #[cfg(target_os = "macos")]
    VtoolNotRun(io::Error),
    /// What vtool says of the binary it does not read.
    #[cfg(target_os = "macos")]
    Vtool(String),
    /// The binary vtool gives no minimum macOS version of.
    #[cfg(target_os = "macos")]
    NoMinimum(PathBuf),
    #[cfg(target_os = "macos")]
    MinimumNotSet(StepError),
    NoticeNotCopied(io::Error),
    /// Neither the arguments nor the environment name a program for `validate-aax`.
    #[cfg(not(target_os = "linux"))]
    NoValidator,
    #[cfg(not(target_os = "linux"))]
    NotBuilt,
    /// The program named did not run, or did not pass the bundle.
    #[cfg(not(target_os = "linux"))]
    Validator(StepError),
}

impl fmt::Display for AaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        /// The one message of an SDK not named and of one not found, which adds the folder.
        const NO_SDK: &str = "no AAX SDK: download it from Avid's developer site, and pass its folder with --aax-sdk or AAX_SDK_DIR";
        #[cfg(target_os = "macos")]
        let minimum_unknown = |f: &mut fmt::Formatter<'_>, why: &dyn fmt::Display| {
            write!(
                f,
                "vtool did not give the AAX binary's minimum macOS version: {why}"
            )
        };
        match self {
            Self::OnLinux => {
                f.write_str("AAX plugins are built on macOS and Windows, where Pro Tools runs")
            }
            Self::NoSdk => f.write_str(NO_SDK),
            Self::NotSdk(folder) => write!(f, "{NO_SDK}: {}", folder.display()),
            Self::FolderUnfit(folder) => write!(
                f,
                "the target folder's path has a character the AAX build on macOS breaks on: move the project, or name a folder in CARGO_TARGET_DIR, to a path without & ' ( ) $ ` ; | < > \" # % or \\: {}",
                folder.display()
            ),
            Self::CMake(error) => write!(f, "CMake did not build the AAX plugin: {error}"),
            #[cfg(target_os = "macos")]
            Self::InformationNotSet(error) => write!(
                f,
                "the copyright could not be written in the AAX bundle's Info.plist: {error}"
            ),
            #[cfg(target_os = "macos")]
            Self::VtoolNotRun(error) => minimum_unknown(f, error),
            #[cfg(target_os = "macos")]
            Self::Vtool(said) => minimum_unknown(f, said),
            #[cfg(target_os = "macos")]
            Self::NoMinimum(binary) => minimum_unknown(f, &binary.display()),
            #[cfg(target_os = "macos")]
            Self::MinimumNotSet(error) => write!(
                f,
                "plutil did not set the AAX bundle's minimum macOS version: {error}"
            ),
            Self::NoticeNotCopied(error) => write!(
                f,
                "the AAX SDK's notice could not be copied into the bundle: {error}"
            ),
            #[cfg(not(target_os = "linux"))]
            Self::NoValidator => f.write_str(
                "no AAX validator: name the program that runs yours on a bundle with --aax-validator or AAX_VALIDATOR",
            ),
            #[cfg(not(target_os = "linux"))]
            Self::NotBuilt => {
                f.write_str("the AAX plugin is not built; run cargo plugframe aax first")
            }
            #[cfg(not(target_os = "linux"))]
            Self::Validator(error) => {
                write!(f, "the AAX plugin failed the validator named: {error}")
            }
        }
    }
}

impl StdError for AaxError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::CMake(error) => Some(error),
            #[cfg(target_os = "macos")]
            Self::MinimumNotSet(error) => Some(error),
            #[cfg(target_os = "macos")]
            Self::VtoolNotRun(error) | Self::InformationNotSet(error) => Some(error),
            Self::NoticeNotCopied(error) => Some(error),
            #[cfg(not(target_os = "linux"))]
            Self::Validator(error) => Some(error),
            #[cfg(not(target_os = "linux"))]
            Self::NoValidator | Self::NotBuilt => None,
            #[cfg(target_os = "macos")]
            Self::Vtool(_) | Self::NoMinimum(_) => None,
            Self::OnLinux | Self::NoSdk | Self::NotSdk(_) | Self::FolderUnfit(_) => None,
        }
    }
}

/// Why a bundle was not validated, or did not pass.
#[derive(Debug)]
pub(crate) enum ValidationError {
    BundleNotBuilt,
    BinaryUnread {
        binary: PathBuf,
        error: io::Error,
    },
    /// The binary of a hot reload shell, which validates nothing of the build a user is given.
    HotReloadShell(PathBuf),
    /// A command that builds a validator failed.
    ValidatorNotBuilt(StepError),
    /// The checkout of a validator's sources could not be started over, or marked as finished.
    CheckoutNotMade(io::Error),
    PluginvalNotFetched(StepError),
    /// The SHA-256 of the archive downloaded, which is not the one plugframe checked.
    PluginvalChanged(String),
    ClapValidator(StepError),
    Vst3Validator(StepError),
    Pluginval(StepError),
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BundleNotBuilt => {
                f.write_str("the bundle is not built; run cargo plugframe bundle first")
            }
            Self::BinaryUnread { binary, error } => write!(
                f,
                "the bundle's binary could not be read: {}: {error}",
                binary.display()
            ),
            Self::HotReloadShell(binary) => write!(
                f,
                "the bundle is a hot reload shell, a development build that loads the package's library: build it without --hot-reload to validate it: {}",
                binary.display()
            ),
            Self::ValidatorNotBuilt(error) => write!(f, "a command failed: {error}"),
            Self::CheckoutNotMade(error) => write!(
                f,
                "a validator's sources could not be checked out anew in the target folder: {error}"
            ),
            Self::PluginvalNotFetched(error) => write!(
                f,
                "pluginval could not be downloaded from its GitHub release and unpacked into the target folder: {error}"
            ),
            Self::PluginvalChanged(digest) => write!(
                f,
                "the pluginval archive downloaded is not the one plugframe checked; its SHA-256 is: {digest}"
            ),
            Self::ClapValidator(error) => {
                write!(f, "the CLAP bundle failed clap-validator: {error}")
            }
            Self::Vst3Validator(error) => {
                write!(f, "the VST3 bundle failed the VST3 validator: {error}")
            }
            Self::Pluginval(error) => write!(f, "the plugin failed pluginval: {error}"),
        }
    }
}

impl StdError for ValidationError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::BinaryUnread { error, .. } | Self::CheckoutNotMade(error) => Some(error),
            Self::ValidatorNotBuilt(error)
            | Self::PluginvalNotFetched(error)
            | Self::ClapValidator(error)
            | Self::Vst3Validator(error)
            | Self::Pluginval(error) => Some(error),
            Self::BundleNotBuilt | Self::HotReloadShell(_) | Self::PluginvalChanged(_) => None,
        }
    }
}
