//! The AAX bundle: the package's library built as a static library, then linked by CMake with plugframe-glue's C++ AAX
//! glue against the developer's Avid AAX SDK, into `target/bundles/<name>.aaxplugin`, for the machine it is built on:
//! arm64 on macOS, x64 on Windows. The SDK is not part of plugframe: its folder is `--aax-sdk`, or `AAX_SDK_DIR`. The
//! bundle carries the SDK's notice file.
//!
//! The bundle is not signed: an AAX plugin unsigned by PACE loads only in Pro Tools Developer, and signing is the
//! distributor's.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::bundle;
use crate::cargo;
use crate::command;
use crate::errors::{AaxError, AaxManifestError, BuildError, Error, ManifestError};
use crate::glue;
use crate::package::{Aax, AaxLayout, AaxReplaced, Kind, Package};

const SDK_VARIABLE: &str = "AAX_SDK_DIR";
const NOTICE: &str = "AAX_SDK_NOTICE.txt";
#[cfg(target_os = "macos")]
const ARCHITECTURE: [&str; 1] = ["-DCMAKE_OSX_ARCHITECTURES=arm64"];
#[cfg(windows)]
const ARCHITECTURE: [&str; 2] = ["-A", "x64"];
/// None: Linux builds no AAX, which `build` refuses before CMake runs.
#[cfg(target_os = "linux")]
const ARCHITECTURE: [&str; 0] = [];

/// The folder of the CMake build the glue has the plugin's `.pdb` written in.
#[cfg(windows)]
const SYMBOLS: &str = "symbols";

/// The C runtime the C++ is built with: the one the package's library is, as the two are linked into one binary, which
/// else would need the Visual C++ Redistributable though the library does not.
#[cfg(windows)]
fn runtime(package: &Package) -> Result<[&'static str; 1], BuildError> {
    Ok([if cargo::has_static_runtime(package)? {
        "-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded"
    } else {
        "-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreadedDLL"
    }])
}

/// None to choose: the system has one.
#[cfg(not(windows))]
#[expect(clippy::unnecessary_wraps, reason = "Windows' may fail")]
fn runtime(_package: &Package) -> Result<[&'static str; 0], BuildError> {
    Ok([])
}

/// The SDK's name for the category the manifest names: an instrument's are the generators', and a MIDI effect's the
/// MIDI effects', which its glue adds to any.
fn category(name: &str) -> Option<&'static str> {
    Some(match name {
        "effect" => "Effect",
        "eq" => "EQ",
        "dynamics" => "Dynamics",
        "pitch-shift" => "PitchShift",
        "reverb" => "Reverb",
        "delay" => "Delay",
        "modulation" => "Modulation",
        "harmonic" => "Harmonic",
        "noise-reduction" => "NoiseReduction",
        "dither" => "Dither",
        "sound-field" => "SoundField",
        "sw-generators" => "SWGenerators",
        "hw-generators" => "HWGenerators",
        "midi-effect" => "MIDIEffect",
        _ => return None,
    })
}

/// `names` as the elements of a C array of string literals, each followed by a comma, its backslashes and quotes
/// escaped.
fn c_strings(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!("\"{}\", ", name.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect()
}

/// Each layout's name in `[package.metadata.plugframe.aax.layouts]`, and its constant in the glue's C header.
const LAYOUTS: [(&str, &str); 34] = [
    ("mono", "PF_LAYOUT_MONO"),
    ("stereo", "PF_LAYOUT_STEREO"),
    ("lcr", "PF_LAYOUT_LCR"),
    ("quad", "PF_LAYOUT_QUAD"),
    ("5.0", "PF_LAYOUT_5_0"),
    ("5.1", "PF_LAYOUT_5_1"),
    ("7.0", "PF_LAYOUT_7_0"),
    ("7.1", "PF_LAYOUT_7_1"),
    ("5.1.2", "PF_LAYOUT_5_1_2"),
    ("5.1.4", "PF_LAYOUT_5_1_4"),
    ("7.1.2", "PF_LAYOUT_7_1_2"),
    ("7.1.4", "PF_LAYOUT_7_1_4"),
    ("9.1.6", "PF_LAYOUT_9_1_6"),
    ("7.0.2", "PF_LAYOUT_7_0_2"),
    ("7.1.6", "PF_LAYOUT_7_1_6"),
    ("ambisonics1", "PF_LAYOUT_AMBISONICS_1"),
    ("ambisonics2", "PF_LAYOUT_AMBISONICS_2"),
    ("ambisonics3", "PF_LAYOUT_AMBISONICS_3"),
    ("ambisonics4", "PF_LAYOUT_AMBISONICS_4"),
    ("ambisonics5", "PF_LAYOUT_AMBISONICS_5"),
    ("ambisonics6", "PF_LAYOUT_AMBISONICS_6"),
    ("ambisonics7", "PF_LAYOUT_AMBISONICS_7"),
    ("lcrs", "PF_LAYOUT_LCRS"),
    ("6.0", "PF_LAYOUT_6_0"),
    ("6.1", "PF_LAYOUT_6_1"),
    ("7.0_sdds", "PF_LAYOUT_7_0_SDDS"),
    ("7.1_sdds", "PF_LAYOUT_7_1_SDDS"),
    ("5.0.2", "PF_LAYOUT_5_0_2"),
    ("5.0.4", "PF_LAYOUT_5_0_4"),
    ("7.0.4", "PF_LAYOUT_7_0_4"),
    ("7.0.6", "PF_LAYOUT_7_0_6"),
    ("9.0.4", "PF_LAYOUT_9_0_4"),
    ("9.1.4", "PF_LAYOUT_9_1_4"),
    ("9.0.6", "PF_LAYOUT_9_0_6"),
];

/// The constants of the input and output layouts a name in `[package.metadata.plugframe.aax.layouts]` gives: a layout's
/// for both, or a pair's, `<input>-<output>` of two layouts, as `mono-stereo`; `None` for any other name.
fn stems(name: &str) -> Option<(&'static str, &'static str)> {
    let constant = |name: &str| {
        LAYOUTS
            .iter()
            .find(|(each, _)| *each == name)
            .map(|(_, constant)| *constant)
    };
    match name.split_once('-') {
        None => constant(name).map(|layout| (layout, layout)),
        Some((input, output)) => {
            Some((constant(input)?, constant(output)?)).filter(|(input, output)| input != output)
        }
    }
}

/// Whether `layout` names a pair, an input of another layout than its output.
fn is_pair(layout: &AaxLayout) -> bool {
    stems(&layout.name).is_some_and(|(input, output)| input != output)
}

/// Each switch of `[package.metadata.plugframe.aax]` for the plugin's AudioSuite plugin, the value of it that adds a
/// property to the AudioSuite plugin's effect, which the other value, the default, does not, and the property as the SDK
/// names it, which is then true.
pub(crate) const AUDIOSUITE_PROPERTIES: [(&str, bool, &str); 8] = [
    ("multi-input-only", true, "AAX_eProperty_MultiInputModeOnly"),
    ("continuous-only", true, "AAX_eProperty_ContinuousOnly"),
    ("preview", false, "AAX_eProperty_DisablePreview"),
    (
        "preview-without-analysis",
        true,
        "AAX_eProperty_AllowPreviewWithoutAnalysis",
    ),
    ("reverse", false, "AAX_eProperty_DisableAudioSuiteReverse"),
    ("destination-track", true, "AAX_eProperty_DestinationTrack"),
    ("dither", true, "AAX_eProperty_NeedsOutputDithered"),
    ("whole-track", true, WHOLE_TRACK),
];

/// The property of `whole-track`, by which the glue's render reads the track past the clip's end too.
const WHOLE_TRACK: &str = "AAX_eProperty_RequestsAllTrackData";

/// The keys of the manifest's that ask for a property of the AudioSuite plugin's effect, each with the property.
fn audiosuite_properties(aax: &Aax) -> impl Iterator<Item = (&'static str, &'static str)> {
    AUDIOSUITE_PROPERTIES
        .into_iter()
        .filter(|(key, adds, _)| aax.audiosuite.flags.contains(&(*key, *adds)))
        .map(|(key, _, property)| (key, property))
}

/// The properties the manifest asks for as the elements of a C array, each followed by a comma.
fn audiosuite_properties_c(aax: &Aax) -> String {
    audiosuite_properties(aax)
        .map(|(_, property)| format!("{property}, "))
        .collect()
}

/// An error for keys of the AudioSuite plugin's the manifest cannot have: any without an AudioSuite plugin, a label of
/// the Analyze button without an analysis one, or a preview without the analysis, where none is required or the preview
/// is turned off.
fn check_audiosuite_keys(aax: &Aax) -> Result<(), AaxManifestError> {
    let keys = &aax.audiosuite;
    let texts = [
        ("clip-suffix", &keys.clip_suffix),
        ("analyze-label", &keys.analyze_label),
        ("render-label", &keys.render_label),
    ];
    let first = audiosuite_properties(aax)
        .map(|(key, _)| key)
        .chain(
            texts
                .iter()
                .filter(|(_, text)| text.is_some())
                .map(|(key, _)| *key),
        )
        .next();
    if let Some(key) = first
        && !has_audiosuite(aax)
        && aax.analysis.is_none()
    {
        return Err(AaxManifestError::KeyWithoutAudioSuite(key));
    }
    if keys.analyze_label.is_some() && aax.analysis.is_none() {
        return Err(AaxManifestError::AnalyzeLabelWithoutAnalysis);
    }
    if keys.flags.contains(&("preview-without-analysis", true)) {
        if !aax.analysis_required {
            return Err(AaxManifestError::PreviewWithoutRequired);
        }
        if keys.flags.contains(&("preview", false)) {
            return Err(AaxManifestError::PreviewTurnedOff);
        }
    }
    Ok(())
}

/// An error for layouts the manifest cannot have: no layout but pairs, keys the layouts replaced, a name of no layout or
/// pair, an entry without an insert id, a pair with an AudioSuite plugin's id, or a processing AudioSuite plugin's id
/// for some layouts only.
fn check_layouts(aax: &Aax) -> Result<(), AaxManifestError> {
    if !aax.replaced.is_empty() {
        return Err(AaxManifestError::KeysReplaced(aax.replaced.clone()));
    }
    for layout in &aax.layouts {
        if stems(&layout.name).is_none() {
            return Err(AaxManifestError::LayoutUnknown(layout.name.clone()));
        }
        if layout.insert.is_none() {
            return Err(AaxManifestError::NoInsert(layout.name.clone()));
        }
        if is_pair(layout) && layout.audiosuite.is_some() {
            return Err(AaxManifestError::PairAudioSuite(layout.name.clone()));
        }
    }
    let layouts: Vec<&AaxLayout> = aax
        .layouts
        .iter()
        .filter(|layout| !is_pair(layout))
        .collect();
    if layouts.is_empty() {
        return Err(AaxManifestError::NoLayouts);
    }
    let audiosuite = layouts
        .iter()
        .filter(|layout| layout.audiosuite.is_some())
        .count();
    if audiosuite != 0 && audiosuite != layouts.len() {
        return Err(AaxManifestError::AudioSuiteHalf);
    }
    Ok(())
}

/// An error for an older insert whose ids are one of the plugin's own, or that is listed twice.
fn check_replaced(aax: &Aax) -> Result<(), AaxManifestError> {
    let mut seen: Vec<&AaxReplaced> = Vec::new();
    for layout in &aax.layouts {
        for replaced in &layout.replaces {
            let ids = || {
                [
                    replaced.manufacturer.clone(),
                    replaced.product.clone(),
                    replaced.insert.clone(),
                ]
            };
            let own = aax
                .layouts
                .iter()
                .flat_map(|layout| [&layout.insert, &layout.audiosuite])
                .chain([&aax.analysis])
                .flatten()
                .any(|id| *id == replaced.insert);
            if own && replaced.manufacturer == aax.manufacturer && replaced.product == aax.product {
                return Err(AaxManifestError::ReplacesItself(layout.name.clone(), ids()));
            }
            if seen.contains(&replaced) {
                return Err(AaxManifestError::ReplacedTwice(layout.name.clone(), ids()));
            }
            seen.push(replaced);
        }
    }
    Ok(())
}

/// An error for AudioSuite plugins the manifest cannot have: an analysis one beside a processing one, which it replaces,
/// the `analysis-renders` key, `disable-handles` without a processing one, the one plugin it turns handles off for, or
/// `analysis-required` without an analysis one.
fn check_audiosuite(aax: &Aax) -> Result<(), AaxManifestError> {
    if aax.analysis_renders {
        return Err(AaxManifestError::AnalysisRendersRemoved);
    }
    if aax.analysis_required && aax.analysis.is_none() {
        return Err(AaxManifestError::RequiredWithoutAnalysis);
    }
    if aax.analysis.is_some() && has_audiosuite(aax) {
        return Err(AaxManifestError::AnalysisWithAudioSuite);
    }
    if aax.disable_handles && !has_audiosuite(aax) {
        return Err(AaxManifestError::HandlesWithoutAudioSuite);
    }
    Ok(())
}

/// An error for what a plugin of `kind` cannot have: an instrument and a MIDI effect have no audio in, so no processing
/// or analysis AudioSuite plugin, and no pair. Their layouts name the layouts of their audio out, or for a MIDI effect
/// the layouts its audio passes through in.
fn check_kind(aax: &Aax, kind: Kind) -> Result<(), AaxManifestError> {
    if kind.is_effect() {
        return Ok(());
    }
    if has_audiosuite(aax) || aax.analysis.is_some() {
        return Err(AaxManifestError::AudioSuiteNotEffect);
    }
    if aax.layouts.iter().any(is_pair) {
        return Err(AaxManifestError::PairNotEffect);
    }
    Ok(())
}

/// An error for `passes-audio` where a plugin of `kind` cannot give its input as its output: an instrument, which has no
/// input, one with a pair of another output, and one with an AudioSuite plugin, which renders what the plugin changes.
fn check_passes_audio(aax: &Aax, kind: Kind) -> Result<(), AaxManifestError> {
    if !aax.passes_audio {
        return Ok(());
    }
    if kind == Kind::Instrument {
        return Err(AaxManifestError::PassesAudioNotIn);
    }
    if has_audiosuite(aax) || aax.analysis.is_some() {
        return Err(AaxManifestError::PassesAudioWithAudioSuite);
    }
    if aax.layouts.iter().any(is_pair) {
        return Err(AaxManifestError::PassesAudioWithPair);
    }
    Ok(())
}

/// Whether the plugin has a processing AudioSuite plugin: each of its layouts has an id for one, as `check_layouts`
/// requires of any.
fn has_audiosuite(aax: &Aax) -> bool {
    aax.layouts.iter().any(|layout| layout.audiosuite.is_some())
}

/// The ids of the layouts other than pairs as the elements of a C array of the glue's `PF_AAX_LayoutIDs`, each followed
/// by a comma: the layout's constant, the insert's id and the processing AudioSuite plugin's, 0 for none. Ids are
/// four-character constants.
fn layouts_c(aax: &Aax) -> String {
    aax.layouts
        .iter()
        .filter(|layout| !is_pair(layout))
        .filter_map(|layout| {
            let (constant, _) = stems(&layout.name)?;
            let insert = layout.insert.as_deref()?;
            let audiosuite = layout
                .audiosuite
                .as_deref()
                .map_or_else(|| "0".to_owned(), |id| format!("'{id}'"));
            Some(format!("{{ {constant}, '{insert}', {audiosuite} }}, "))
        })
        .collect()
}

/// The pairs' ids as the elements of a C array of the glue's `PF_AAX_PairIDs`, each followed by a comma: the input's
/// constant, the output's and the insert's id.
fn pairs_c(aax: &Aax) -> String {
    aax.layouts
        .iter()
        .filter(|layout| is_pair(layout))
        .filter_map(|layout| {
            let (input, output) = stems(&layout.name)?;
            let insert = layout.insert.as_deref()?;
            Some(format!("{{ {input}, {output}, '{insert}' }}, "))
        })
        .collect()
}

/// The older inserts the plugin's take the place of, as the elements of two C arrays of the glue's, each followed by a
/// comma: each older insert's ids, those of one of the plugin's together, and for each of the plugin's that has any,
/// its id, where its first one is and how many it has.
fn replaced_c(aax: &Aax) -> (String, String) {
    let (mut ids, mut inserts) = (String::new(), String::new());
    let mut first = 0;
    for layout in &aax.layouts {
        let Some(insert) = layout.insert.as_deref() else {
            continue;
        };
        if layout.replaces.is_empty() {
            continue;
        }
        for replaced in &layout.replaces {
            ids.push_str(&format!(
                "{{ '{}', '{}', '{}' }}, ",
                replaced.manufacturer, replaced.product, replaced.insert
            ));
        }
        let count = layout.replaces.len();
        inserts.push_str(&format!("{{ '{insert}', {first}, {count} }}, "));
        first += count;
    }
    (ids, inserts)
}

/// An error for a bundle's `name` with a character the shell takes as its own where it stands unquoted, spaces aside:
/// the AAX SDK's build on macOS writes the bundle's `PkgInfo` by a command that has the bundle's path so.
fn check_name(name: &str) -> Result<(), ManifestError> {
    if name.contains(['&', '\'', '(', ')', '$', '`']) {
        return Err(ManifestError::NameAaxSdk(name.to_owned()));
    }
    Ok(())
}

/// An error for a target folder in whose path a character is that the AAX build on macOS breaks on. The SDK's command that
/// writes the `PkgInfo` has the path unquoted, by which one at `R&D` would write the file `R` beside that folder; the
/// characters the shell does not mind stop CMake or the Makefiles it writes, as builds in such folders showed.
fn check_folder(folder: &Path) -> Result<(), AaxError> {
    let broken = [
        '&', '\'', '(', ')', '$', '`', ';', '|', '<', '>', '"', '#', '%', '\\',
    ];
    if folder.to_string_lossy().contains(broken) {
        return Err(AaxError::FolderUnfit(folder.to_path_buf()));
    }
    Ok(())
}

/// Builds the static library and the bundle, against the SDK in `sdk`, or the one `AAX_SDK_DIR` names.
pub(crate) fn build(
    package: &Package,
    build: &cargo::Build,
    sdk: Option<&Path>,
) -> Result<(), Error> {
    // Before the build, which a version CMake does not take would fail after.
    let version = package.glue_version()?;
    package.check_cmake_name()?;
    if cfg!(target_os = "macos") {
        check_name(&package.bundle_name)?;
        check_folder(&package.target_directory)?;
    }
    let aax = package.aax.as_ref().ok_or(ManifestError::NoAax)?;
    let category =
        category(&aax.category).ok_or_else(|| ManifestError::AaxCategory(aax.category.clone()))?;
    check_layouts(aax)?;
    // An instrument's or a MIDI effect's AudioSuite keys are refused as such before what the effect's would need.
    check_kind(aax, package.kind)?;
    check_audiosuite(aax)?;
    check_audiosuite_keys(aax)?;
    check_passes_audio(aax, package.kind)?;
    check_replaced(aax)?;
    // Pro Tools, the one AAX host, runs on macOS and Windows; the manifest is checked all the same.
    if cfg!(target_os = "linux") {
        return Err(AaxError::OnLinux.into());
    }
    let sdk = sdk_folder(sdk).ok_or(AaxError::NoSdk)?;
    // CMake runs in its build folder: the SDK's path is made absolute first, without the `\\?\` prefix Windows'
    // canonical paths carry, which MSVC cannot open the SDK's sources through.
    let sdk = std::path::absolute(&sdk)
        .ok()
        .filter(|sdk| is_sdk(sdk))
        .ok_or(AaxError::NotSdk(sdk))?;
    let glue = glue::folder(package, build)?;
    let library = cargo::build_static_library(package, build)?;
    let reload = glue::reload_library(&library, build)?;
    let cmake_build = package
        .target_directory
        .join("aax-build")
        .join(&package.name);
    let bundles = package.target_directory.join("bundles");
    let source = glue.join("cpp/aax");
    glue::clear_stale_build(&cmake_build, &source)?;
    let define = |name: &str, value: &str| format!("-D{name}={value}");
    let (replaced_ids, replaced_inserts) = replaced_c(aax);
    command::run(
        Command::new("cmake")
            .arg("-S")
            .arg(&source)
            .arg("-B")
            .arg(&cmake_build)
            .arg(define(
                "PF_CARGO_PLUGFRAME_VERSION",
                glue::CARGO_PLUGFRAME_VERSION,
            ))
            .arg(define("PF_NAME", &package.bundle_name))
            .arg(define(
                "PF_COPYRIGHT",
                package.copyright.as_deref().unwrap_or(&aax.vendor),
            ))
            .arg(define("PF_VENDOR", &aax.vendor))
            .arg(define("PF_BUNDLE_ID", &package.bundle_id))
            .arg(define("PF_VERSION", &version))
            .arg(define("PF_KIND", package.kind.name()))
            .arg(define("PF_AAX_MANUFACTURER", &aax.manufacturer))
            .arg(define("PF_AAX_PRODUCT", &aax.product))
            .arg(define("PF_AAX_LAYOUTS_C", &layouts_c(aax)))
            .arg(define("PF_AAX_PAIRS_C", &pairs_c(aax)))
            .arg(define("PF_AAX_REPLACED_C", &replaced_ids))
            .arg(define("PF_AAX_REPLACED_INSERTS_C", &replaced_inserts))
            .arg(define(
                "PF_AAX_HAS_AUDIOSUITE",
                if has_audiosuite(aax) { "1" } else { "0" },
            ))
            .arg(define("PF_AAX_CATEGORY", category))
            .arg(define(
                "PF_AAX_MULTI_MONO_KEY",
                match aax.multi_mono {
                    None => "none",
                    Some(true) => "true",
                    Some(false) => "false",
                },
            ))
            // The glue of plugframe 0.3 asks for this in place of the key.
            .arg(define(
                "PF_AAX_MULTI_MONO",
                if aax.multi_mono == Some(false) {
                    "0"
                } else {
                    "1"
                },
            ))
            .arg(define(
                "PF_AAX_GROUP_PAGES",
                if aax.group_pages { "1" } else { "0" },
            ))
            .arg(define(
                "PF_AAX_DISABLE_HANDLES",
                if aax.disable_handles { "1" } else { "0" },
            ))
            .arg(define(
                "PF_AAX_ANALYSIS_REQUIRED",
                if aax.analysis_required { "1" } else { "0" },
            ))
            .arg(define(
                "PF_AAX_AUDIOSUITE_PROPERTIES_C",
                &audiosuite_properties_c(aax),
            ))
            .arg(define(
                "PF_AAX_CLIP_SUFFIX",
                aax.audiosuite.clip_suffix.as_deref().unwrap_or_default(),
            ))
            .arg(define(
                "PF_AAX_ANALYZE_LABEL",
                aax.audiosuite.analyze_label.as_deref().unwrap_or_default(),
            ))
            .arg(define(
                "PF_AAX_RENDER_LABEL",
                aax.audiosuite.render_label.as_deref().unwrap_or_default(),
            ))
            .arg(define(
                "PF_AAX_PASSES_AUDIO",
                if aax.passes_audio { "1" } else { "0" },
            ))
            .arg(define(
                "PF_AAX_HIDDEN_IN_MENUS",
                if aax.show_in_menus { "0" } else { "1" },
            ))
            .arg(define("PF_EFFECT_ID", &aax.effect_id))
            .arg(define("PF_ANALYSIS_EFFECT_ID", &aax.analysis_effect_id))
            .arg(define("PF_AAX_SHORT_NAMES_C", &c_strings(&aax.short_names)))
            .arg(define(
                "PF_AAX_ANALYSIS",
                aax.analysis.as_deref().unwrap_or_default(),
            ))
            .arg(define("PF_RUST_LIBRARY", &library.to_string_lossy()))
            .arg(define("PF_RELOAD_DYLIB", &reload))
            .arg(define("AAX_SDK_DIR", &sdk.to_string_lossy()))
            .arg(define(
                "AAX_SDK_PLUGIN_OUTPUT_DIRECTORY",
                &bundles.to_string_lossy(),
            ))
            .args(runtime(package)?)
            .args(ARCHITECTURE)
            .arg(define("CMAKE_BUILD_TYPE", "Release")),
    )
    .map_err(AaxError::CMake)?;
    let bundle = path(package);
    let binary = binary(package, &bundle);
    let resources = bundle.join("Contents/Resources");
    link(&cmake_build, &binary, &resources)?;
    #[cfg(windows)]
    {
        let symbols = cmake_build
            .join(SYMBOLS)
            .join(format!("{}.pdb", package.bundle_name));
        bundle::keep_symbols(package, build, "aax", &symbols)?;
        let copyright = package.copyright.as_deref().unwrap_or(&aax.vendor);
        crate::version_info::write(package, Some(&aax.vendor), Some(copyright), &binary)?;
    }
    #[cfg(target_os = "macos")]
    {
        bundle::strip_locals(&binary, build)?;
        let plist = bundle.join("Contents/Info.plist");
        let copyright = package.copyright.as_deref().unwrap_or(&aax.vendor);
        set_information(&plist, &format!("{version}, {copyright}"))?;
        set_minimum_macos(&binary, &plist)?;
    }
    let notice = fs::read_to_string(sdk.join("LICENSE.txt")).map_err(AaxError::NoticeNotCopied)?;
    fs::create_dir_all(&resources)
        .and_then(|()| fs::write(resources.join(NOTICE), notice))
        .map_err(AaxError::NoticeNotCopied)?;
    bundle::copy_resources(package, &resources)?;
    bundle::note_folders(package, build, &binary, &bundle)?;
    Ok(())
}

/// The binary of `bundle`, the package's AAX bundle, which Pro Tools loads of it.
pub(crate) fn binary(package: &Package, bundle: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    return bundle::binary(package, bundle);
    #[cfg(not(target_os = "macos"))]
    bundle
        .join("Contents")
        .join("x64")
        .join(format!("{}.aaxplugin", package.bundle_name))
}

/// Builds the bundle whose binary is `binary` and whose resources are in `resources`, as `cmake_build` is configured.
///
/// CMake builds into the bundle a build before left, and into its own folder. What it links the package's library into,
/// the binary and the program that writes the page table, is removed first: cargo puts a library it built before back
/// with the time it had, as where a feature is turned off again, which the link would take for no change, leaving the
/// code of the build between. The resources are put back from nothing: the page table by the build, which writes it
/// every time, and by the caller the SDK's notice and the manifest's resources, and no file the manifest no longer names.
fn link(cmake_build: &Path, binary: &Path, resources: &Path) -> Result<(), Error> {
    if resources.exists() {
        fs::remove_dir_all(resources).map_err(BuildError::OldBundleNotRemoved)?;
    }
    let page_table = format!("PF_AAX_PageTable{}", env::consts::EXE_SUFFIX);
    // Visual Studio and Xcode build into a folder of the configuration's name, the other generators into the folder.
    for linked in [
        binary,
        &cmake_build.join(&page_table),
        &cmake_build.join("Release").join(&page_table),
    ] {
        match fs::remove_file(linked) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(BuildError::OldBundleNotRemoved(error).into());
            }
            _ => {}
        }
    }
    command::run(Command::new("cmake").arg("--build").arg(cmake_build).args([
        "--config",
        "Release",
        "--parallel",
    ]))
    .map_err(|error| AaxError::CMake(error).into())
}

/// Where the bundle is built.
pub(crate) fn path(package: &Package) -> PathBuf {
    package
        .target_directory
        .join("bundles")
        .join(format!("{}.aaxplugin", package.bundle_name))
}

/// The folder the SDK is looked for in: `given`, `--aax-sdk`'s, or else the one `AAX_SDK_DIR` names.
pub(crate) fn sdk_folder(given: Option<&Path>) -> Option<PathBuf> {
    given
        .map(Path::to_path_buf)
        .or_else(|| env::var_os(SDK_VARIABLE).map(PathBuf::from))
}

/// Whether `folder` holds the SDK, by the file the glue's CMake build reads of it.
pub(crate) fn is_sdk(folder: &Path) -> bool {
    folder.join("cmake/AAX_SDKFunctions.cmake").exists()
}

/// Gives the property list `plist` the text `information`, the version and the copyright, as XML: the SDK's CMake
/// functions put the copyright there as it is, by which an `&` or a `<` breaks the list, and cut it at a semicolon. A
/// list without the entry stays as it is.
#[cfg(target_os = "macos")]
fn set_information(plist: &Path, information: &str) -> Result<(), AaxError> {
    let list = fs::read_to_string(plist).map_err(AaxError::InformationNotSet)?;
    let entry = list
        .split_once("<key>CFBundleGetInfoString</key>")
        .and_then(|(before, after)| Some((before, after.split_once("</string>")?.1)));
    let Some((before, after)) = entry else {
        return Ok(());
    };
    let list = format!(
        "{before}<key>CFBundleGetInfoString</key>\n\t<string>{}</string>{after}",
        bundle::xml(information)
    );
    fs::write(plist, list).map_err(AaxError::InformationNotSet)
}

/// The SDK's property list gives a fixed minimum macOS. Use the deployment target of the linked arm64 binary,
/// including on an incremental build that recreated the property list without relinking.
#[cfg(target_os = "macos")]
fn set_minimum_macos(binary: &Path, plist: &Path) -> Result<(), AaxError> {
    let output = Command::new("vtool")
        .arg("-show-build")
        .arg(binary)
        .output()
        .map_err(AaxError::VtoolNotRun)?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        return Err(AaxError::Vtool(said));
    }
    let build = String::from_utf8_lossy(&output.stdout);
    let minimum = build
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("minos "))
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .ok_or_else(|| AaxError::NoMinimum(binary.to_path_buf()))?;
    command::run(
        Command::new("plutil")
            .args(["-replace", "LSMinimumSystemVersion", "-string", minimum])
            .arg(plist),
    )
    .map_err(AaxError::MinimumNotSet)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;
    use crate::package::AaxAudioSuite;

    #[test]
    fn a_name_the_sdk_s_build_breaks_on_is_refused() {
        for name in [
            "Drum & Bass",
            "Gain's",
            "Gain (Pro",
            "Gain Pro)",
            "Ca$h",
            "Gain `x",
        ] {
            assert_eq!(
                check_name(name),
                Err(ManifestError::NameAaxSdk(name.to_owned()))
            );
        }
        assert_eq!(check_name("#1 M@ster {x}, [Pro] + 2!"), Ok(()));
    }

    #[test]
    fn a_target_folder_the_build_breaks_on_is_refused() {
        for folder in [
            "R&D", "it's", "a (1", "1) a", "Ca$h", "a`b", "a;b", "a|b", "a<b", "a>b", "a\"b",
            "a#b", "100%", "a\\b",
        ] {
            let folder = Path::new("/plugins").join(folder).join("target");
            assert!(
                matches!(check_folder(&folder), Err(AaxError::FolderUnfit(refused)) if refused == folder),
                "{}",
                folder.display()
            );
        }
        assert!(check_folder(Path::new("/My @plugins, [x] {y} ~*!/é/target")).is_ok());
    }

    /// A layout's ids, the AudioSuite plugin's where `audiosuite` is given.
    fn layout(name: &str, insert: &str, audiosuite: Option<&str>) -> AaxLayout {
        AaxLayout {
            name: name.to_owned(),
            insert: Some(insert.to_owned()),
            audiosuite: audiosuite.map(str::to_owned),
            replaces: Vec::new(),
        }
    }

    fn aax(audiosuite: bool, analysis: bool, analysis_renders: bool) -> Aax {
        let code = |present: bool, code: &str| present.then(|| code.to_owned());
        Aax {
            manufacturer: "Pfrm".to_owned(),
            product: "PfTs".to_owned(),
            layouts: vec![
                layout("mono", "PfT1", audiosuite.then_some("PfT3")),
                layout("stereo", "PfT2", audiosuite.then_some("PfT4")),
            ],
            replaced: Vec::new(),
            analysis: code(analysis, "PfT5"),
            analysis_required: false,
            analysis_renders,
            vendor: "plugframe".to_owned(),
            category: "effect".to_owned(),
            effect_id: "dev.plugframe.test".to_owned(),
            analysis_effect_id: "dev.plugframe.test.analysis".to_owned(),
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
    fn a_library_put_back_with_an_older_time_is_linked_again() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let at = |name: &str| folder.path().join(name);
        let (library, cmake_build) = (at("library"), at("build"));
        let page_table = cmake_build.join(format!("PF_AAX_PageTable{}", env::consts::EXE_SUFFIX));
        let (binary, resources) = (at("bundle/binary"), at("bundle/Resources"));
        // Copies stand for the links, which `cmake --build` makes again by the same times.
        fs::write(
            at("CMakeLists.txt"),
            "cmake_minimum_required(VERSION 3.19)\nproject(bundle NONE)\n\
             foreach(linked ${BINARY} ${PAGE_TABLE})\n\
             add_custom_command(OUTPUT ${linked} DEPENDS ${LIBRARY}\n\
             COMMAND ${CMAKE_COMMAND} -E copy ${LIBRARY} ${linked})\n\
             endforeach()\n\
             add_custom_target(bundle ALL DEPENDS ${BINARY} ${PAGE_TABLE})\n",
        )
        .expect("the test's temporary folder can be written");
        // Cargo gives a library it built before back with the time it had.
        let build_library = |text: &str| {
            fs::write(&library, text)
                .and_then(|()| fs::File::options().write(true).open(&library))
                .and_then(|file| file.set_modified(UNIX_EPOCH + Duration::from_secs(1 << 30)))
                .expect("the test's temporary folder can be written");
        };
        let define = |name: &str, path: &Path| {
            // CMake reads a backslash as an escape.
            let path = path.to_string_lossy().replace('\\', "/");
            format!("-D{name}={path}")
        };
        fs::create_dir(at("bundle")).expect("the test's temporary folder can be written");
        build_library("with the feature");
        command::run(
            Command::new("cmake")
                .arg("-S")
                .arg(folder.path())
                .arg("-B")
                .arg(&cmake_build)
                .arg(define("LIBRARY", &library))
                .arg(define("BINARY", &binary))
                .arg(define("PAGE_TABLE", &page_table)),
        )
        .expect("CMake configures the folder");
        for text in ["with the feature", "without it"] {
            build_library(text);
            link(&cmake_build, &binary, &resources).expect("CMake builds the folder");
            for linked in [&binary, &page_table] {
                assert_eq!(fs::read_to_string(linked).ok().as_deref(), Some(text));
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_copyright_with_markup_is_in_the_property_list_as_the_manifest_has_it() {
        let folder = tempfile::tempdir().expect("the test's temporary folder can be written");
        let plist = folder.path().join("Info.plist");
        // As the SDK's functions write it, cut at the semicolon.
        fs::write(
            &plist,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\
             \t<key>CFBundleGetInfoString</key>\n\t<string>1.2.3, A & B <C></string>\n\
             \t<key>CFBundleName</key>\n\t<string>Plugin</string>\n</dict>\n</plist>\n",
        )
        .expect("the test's temporary folder can be written");
        let information = "1.2.3, A & B <C>; D";
        set_information(&plist, information).expect("the test's temporary folder can be written");
        for (key, expected) in [
            ("CFBundleGetInfoString", information),
            ("CFBundleName", "Plugin"),
        ] {
            let output = Command::new("plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&plist)
                .output()
                .expect("plutil runs");
            assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), expected);
        }
    }

    #[test]
    fn a_plugin_that_passes_its_audio_has_an_input_and_nothing_else_to_render() {
        let passes = |audiosuite, analysis| Aax {
            passes_audio: true,
            ..aax(audiosuite, analysis, false)
        };
        let insert = passes(false, false);
        for kind in [Kind::Effect, Kind::MidiControlledEffect, Kind::MidiEffect] {
            assert_eq!(check_passes_audio(&insert, kind), Ok(()));
        }
        assert_eq!(
            check_passes_audio(&insert, Kind::Instrument),
            Err(AaxManifestError::PassesAudioNotIn)
        );
        for (audiosuite, analysis) in [(true, false), (false, true)] {
            assert_eq!(
                check_passes_audio(&passes(audiosuite, analysis), Kind::Effect),
                Err(AaxManifestError::PassesAudioWithAudioSuite)
            );
        }
        let mut pair = passes(false, false);
        pair.layouts.push(layout("mono-stereo", "PfT6", None));
        assert_eq!(
            check_passes_audio(&pair, Kind::Effect),
            Err(AaxManifestError::PassesAudioWithPair)
        );
    }

    #[test]
    fn an_analysis_is_the_one_audiosuite_plugin() {
        assert_eq!(check_audiosuite(&aax(false, true, false)), Ok(()));
        assert_eq!(check_audiosuite(&aax(true, false, false)), Ok(()));
        assert_eq!(
            check_audiosuite(&aax(true, true, false)),
            Err(AaxManifestError::AnalysisWithAudioSuite)
        );
        assert_eq!(
            check_audiosuite(&aax(false, true, true)),
            Err(AaxManifestError::AnalysisRendersRemoved)
        );
    }

    #[test]
    fn handles_are_turned_off_only_for_a_processing_audiosuite_plugin() {
        let without_handles = |audiosuite, analysis| Aax {
            disable_handles: true,
            ..aax(audiosuite, analysis, false)
        };
        assert_eq!(check_audiosuite(&without_handles(true, false)), Ok(()));
        for analysis in [false, true] {
            assert_eq!(
                check_audiosuite(&without_handles(false, analysis)),
                Err(AaxManifestError::HandlesWithoutAudioSuite)
            );
        }
    }

    #[test]
    fn an_analysis_is_required_only_of_a_plugin_with_an_analysis_audiosuite_plugin() {
        let required = |audiosuite, analysis| Aax {
            analysis_required: true,
            ..aax(audiosuite, analysis, false)
        };
        assert_eq!(check_audiosuite(&required(false, true)), Ok(()));
        for audiosuite in [false, true] {
            assert_eq!(
                check_audiosuite(&required(audiosuite, false)),
                Err(AaxManifestError::RequiredWithoutAnalysis)
            );
        }
    }

    #[test]
    fn a_key_of_the_audiosuite_plugin_s_adds_its_property_and_none_at_its_default() {
        let all = |adding: bool| {
            let mut aax = aax(true, false, false);
            aax.audiosuite.flags = AUDIOSUITE_PROPERTIES
                .map(|(key, adds, _)| (key, adds == adding))
                .to_vec();
            aax
        };
        assert_eq!(
            audiosuite_properties_c(&all(true)),
            "AAX_eProperty_MultiInputModeOnly, AAX_eProperty_ContinuousOnly, AAX_eProperty_DisablePreview, \
             AAX_eProperty_AllowPreviewWithoutAnalysis, AAX_eProperty_DisableAudioSuiteReverse, \
             AAX_eProperty_DestinationTrack, AAX_eProperty_NeedsOutputDithered, AAX_eProperty_RequestsAllTrackData, "
        );
        assert_eq!(audiosuite_properties_c(&all(false)), "");
    }

    #[test]
    fn the_audiosuite_keys_need_the_plugin_they_are_for() {
        let with = |audiosuite, analysis, keys: AaxAudioSuite| Aax {
            audiosuite: keys,
            ..aax(audiosuite, analysis, false)
        };
        let flags = |flags: &[(&'static str, bool)]| AaxAudioSuite {
            flags: flags.to_vec(),
            ..AaxAudioSuite::default()
        };
        let suffix = || AaxAudioSuite {
            clip_suffix: Some("-fixed".to_owned()),
            ..AaxAudioSuite::default()
        };
        let analyze = || AaxAudioSuite {
            analyze_label: Some("Listen".to_owned()),
            ..AaxAudioSuite::default()
        };
        let whole = || flags(&[("whole-track", true)]);
        for (audiosuite, analysis) in [(true, false), (false, true)] {
            for keys in [whole(), suffix()] {
                assert_eq!(
                    check_audiosuite_keys(&with(audiosuite, analysis, keys)),
                    Ok(())
                );
            }
        }
        for (keys, key) in [
            (whole(), "whole-track"),
            (suffix(), "clip-suffix"),
            (analyze(), "analyze-label"),
        ] {
            assert_eq!(
                check_audiosuite_keys(&with(false, false, keys)),
                Err(AaxManifestError::KeyWithoutAudioSuite(key))
            );
        }
        // A key at its default asks for nothing.
        assert_eq!(
            check_audiosuite_keys(&with(false, false, flags(&[("preview", true)]))),
            Ok(())
        );
        assert_eq!(check_audiosuite_keys(&with(false, true, analyze())), Ok(()));
        assert_eq!(
            check_audiosuite_keys(&with(true, false, analyze())),
            Err(AaxManifestError::AnalyzeLabelWithoutAnalysis)
        );
    }

    #[test]
    fn a_preview_without_the_analysis_needs_one_required_and_a_preview() {
        let check = |required, flags: &[(&'static str, bool)]| {
            let mut aax = aax(false, true, false);
            aax.analysis_required = required;
            aax.audiosuite.flags = flags.to_vec();
            check_audiosuite_keys(&aax)
        };
        let without = ("preview-without-analysis", true);
        assert_eq!(check(true, &[without]), Ok(()));
        assert_eq!(
            check(false, &[without]),
            Err(AaxManifestError::PreviewWithoutRequired)
        );
        assert_eq!(
            check(true, &[("preview", false), without]),
            Err(AaxManifestError::PreviewTurnedOff)
        );
    }

    #[test]
    fn each_layout_needs_a_known_name_and_an_insert_and_audiosuite_ids_go_with_each_or_none() {
        assert_eq!(check_layouts(&aax(true, false, false)), Ok(()));
        let mut half = aax(false, false, false);
        half.layouts.push(layout("5.1", "PfT6", Some("PfT7")));
        assert_eq!(check_layouts(&half), Err(AaxManifestError::AudioSuiteHalf));
        let mut unknown = aax(false, false, false);
        unknown.layouts.push(layout("3.1", "PfT6", None));
        assert_eq!(
            check_layouts(&unknown),
            Err(AaxManifestError::LayoutUnknown("3.1".to_owned()))
        );
        let mut without = aax(false, false, false);
        without.layouts[0].insert = None;
        assert_eq!(
            check_layouts(&without),
            Err(AaxManifestError::NoInsert("mono".to_owned()))
        );
        let mut none = aax(false, false, false);
        none.layouts.clear();
        assert_eq!(check_layouts(&none), Err(AaxManifestError::NoLayouts));
    }

    #[test]
    fn a_manifest_with_the_keys_the_layouts_replaced_is_told_to_move_them() {
        let mut old = aax(false, false, false);
        old.replaced = vec!["mono", "stereo"];
        assert_eq!(
            check_layouts(&old),
            Err(AaxManifestError::KeysReplaced(vec!["mono", "stereo"]))
        );
    }

    #[test]
    fn only_an_effect_has_audiosuite_plugins() {
        for kind in [Kind::Effect, Kind::MidiControlledEffect] {
            assert_eq!(check_kind(&aax(true, false, false), kind), Ok(()));
            assert_eq!(check_kind(&aax(false, true, false), kind), Ok(()));
        }
        for kind in [Kind::Instrument, Kind::MidiEffect] {
            // Layouts with an insert id each, which name an instrument's outputs, are its whole manifest.
            let insert_only = aax(false, false, false);
            assert_eq!(check_layouts(&insert_only), Ok(()));
            assert_eq!(check_kind(&insert_only, kind), Ok(()));
            assert_eq!(
                check_kind(&aax(true, false, false), kind),
                Err(AaxManifestError::AudioSuiteNotEffect)
            );
            assert_eq!(
                check_kind(&aax(false, true, false), kind),
                Err(AaxManifestError::AudioSuiteNotEffect)
            );
        }
    }

    #[test]
    fn a_pair_is_an_effect_insert_of_two_known_layouts() {
        let mut pair = aax(true, false, false);
        pair.layouts.push(layout("mono-stereo", "PfT6", None));
        assert_eq!(check_layouts(&pair), Ok(()));
        assert_eq!(check_kind(&pair, Kind::Effect), Ok(()));
        let mut audiosuite = aax(true, false, false);
        audiosuite
            .layouts
            .push(layout("mono-stereo", "PfT6", Some("PfT7")));
        assert_eq!(
            check_layouts(&audiosuite),
            Err(AaxManifestError::PairAudioSuite("mono-stereo".to_owned()))
        );
        for name in ["mono-mono", "mono-3.1", "mono-stereo-quad"] {
            let mut unknown = aax(false, false, false);
            unknown.layouts.push(layout(name, "PfT6", None));
            assert_eq!(
                check_layouts(&unknown),
                Err(AaxManifestError::LayoutUnknown(name.to_owned()))
            );
        }
        let mut only = aax(false, false, false);
        only.layouts = vec![layout("mono-stereo", "PfT6", None)];
        assert_eq!(check_layouts(&only), Err(AaxManifestError::NoLayouts));
        let mut instrument = aax(false, false, false);
        instrument.layouts.push(layout("mono-stereo", "PfT6", None));
        for kind in [Kind::Instrument, Kind::MidiEffect] {
            assert_eq!(
                check_kind(&instrument, kind),
                Err(AaxManifestError::PairNotEffect)
            );
        }
    }

    #[test]
    fn the_generators_and_midi_effects_are_categories() {
        assert_eq!(category("sw-generators"), Some("SWGenerators"));
        assert_eq!(category("hw-generators"), Some("HWGenerators"));
        assert_eq!(category("midi-effect"), Some("MIDIEffect"));
        assert_eq!(category("instrument"), None);
    }

    #[test]
    fn the_layouts_are_written_as_c_with_their_ids() {
        assert_eq!(
            layouts_c(&aax(true, false, false)),
            "{ PF_LAYOUT_MONO, 'PfT1', 'PfT3' }, { PF_LAYOUT_STEREO, 'PfT2', 'PfT4' }, "
        );
        assert_eq!(
            layouts_c(&aax(false, false, false)),
            "{ PF_LAYOUT_MONO, 'PfT1', 0 }, { PF_LAYOUT_STEREO, 'PfT2', 0 }, "
        );
        assert_eq!(pairs_c(&aax(false, false, false)), "");
    }

    #[test]
    fn a_pair_is_written_apart_from_the_layouts() {
        let mut pair = aax(true, false, false);
        pair.layouts.insert(0, layout("mono-stereo", "PfT6", None));
        assert_eq!(
            layouts_c(&pair),
            "{ PF_LAYOUT_MONO, 'PfT1', 'PfT3' }, { PF_LAYOUT_STEREO, 'PfT2', 'PfT4' }, "
        );
        assert_eq!(
            pairs_c(&pair),
            "{ PF_LAYOUT_MONO, PF_LAYOUT_STEREO, 'PfT6' }, "
        );
    }

    /// The insert `insert` of an older plugin of the maker `manufacturer`.
    fn older(manufacturer: &str, insert: &str) -> AaxReplaced {
        AaxReplaced {
            manufacturer: manufacturer.to_owned(),
            product: "PfTs".to_owned(),
            insert: insert.to_owned(),
        }
    }

    #[test]
    fn the_older_inserts_are_written_as_c_by_the_insert_that_takes_their_place() {
        let mut replacing = aax(false, false, false);
        assert_eq!(replaced_c(&replacing), (String::new(), String::new()));
        replacing.layouts.push(layout("5.1", "PfT6", None));
        replacing.layouts[0].replaces = vec![older("OldM", "Old1"), older("OldN", "Old1")];
        replacing.layouts[2].replaces = vec![older("OldM", "Old6")];
        assert_eq!(check_replaced(&replacing), Ok(()));
        assert_eq!(
            replaced_c(&replacing),
            (
                "{ 'OldM', 'PfTs', 'Old1' }, { 'OldN', 'PfTs', 'Old1' }, { 'OldM', 'PfTs', 'Old6' }, "
                    .to_owned(),
                "{ 'PfT1', 0, 2 }, { 'PfT6', 2, 1 }, ".to_owned(),
            )
        );
    }

    #[test]
    fn an_older_insert_is_another_plugin_s_and_becomes_one() {
        for own in ["PfT1", "PfT2", "PfT4"] {
            let mut itself = aax(true, false, false);
            itself.layouts[0].replaces = vec![older("Pfrm", own)];
            assert!(
                matches!(
                    check_replaced(&itself),
                    Err(AaxManifestError::ReplacesItself(..))
                ),
                "{own}"
            );
            // Another maker's of the same id is another plugin's.
            itself.layouts[0].replaces = vec![older("OldM", own)];
            assert_eq!(check_replaced(&itself), Ok(()));
        }
        let mut twice = aax(false, false, false);
        for layout in &mut twice.layouts {
            layout.replaces = vec![older("OldM", "Old1")];
        }
        assert_eq!(
            check_replaced(&twice),
            Err(AaxManifestError::ReplacedTwice(
                "stereo".to_owned(),
                ["OldM", "PfTs", "Old1"].map(str::to_owned)
            ))
        );
    }
}
