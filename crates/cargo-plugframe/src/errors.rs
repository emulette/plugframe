//! The error messages cargo-plugframe ends with, and the usage.

pub(crate) const USAGE: &str = "usage: cargo plugframe <bundle | au | aax [--aax-sdk <folder>]> [-p <package>] [--release] [--features <features>] [--locked] [--hot-reload], or cargo plugframe <validate | validate-au> [-p <package>]";
pub(crate) const METADATA_RUNS: &str = "cargo metadata runs";
pub(crate) const METADATA_READS: &str = "cargo metadata gives JSON of its format version 1";
pub(crate) const PACKAGE_NOT_FOUND: &str = "no plugin package: name one with -p, whose library is a cdylib and whose manifest has [package.metadata.plugframe] with name and bundle-id";
pub(crate) const PACKAGES_SEVERAL: &str =
    "the workspace has more than one plugin package: name one with -p";
pub(crate) const NAME_NOT_A_FILE_NAME: &str = "[package.metadata.plugframe] name is not a file name the bundles can have: give one without / \\ < > : \" | ? * or control characters, not starting with a dot or ending in a dot or a space, and not a name Windows keeps for a device, as CON, NUL or COM1";
pub(crate) const KIND_UNKNOWN: &str = "[package.metadata.plugframe] kind is none of effect, midi-controlled-effect, instrument and midi-effect";
pub(crate) const CARGO_FAILED: &str = "cargo build failed";
pub(crate) const LIBRARY_NOT_BUILT: &str = "cargo built the package without the library its crate types name: make it a cdylib and a staticlib";
pub(crate) const CODE_NOT_FOUR_CHARACTERS: &str =
    "a code in [package.metadata.plugframe] is not four ASCII characters";
pub(crate) const CODE_UNQUOTABLE: &str = "a code in [package.metadata.plugframe] has ', \\, &, < or >, which the AAX build would take for another code and which breaks the AU's property list";
pub(crate) const PLUGIN_ID_SHARED: &str = "two of the insert, audiosuite and analysis ids in [package.metadata.plugframe.aax] are the same: Pro Tools takes each for a plugin of its own";
pub(crate) const BUNDLE_NOT_WRITTEN: &str = "the bundle could not be written";
pub(crate) const FORMAT_UNKNOWN: &str =
    "[package.metadata.plugframe] formats names a format other than vst3 and clap";
pub(crate) const RESOURCE_NOT_COPIED: &str =
    "a file [package.metadata.plugframe] resources names could not be copied into the bundle";
#[cfg(target_os = "macos")]
pub(crate) const CODESIGN_FAILED: &str = "codesign did not sign the bundle";
#[cfg(target_os = "macos")]
pub(crate) const INSTALL_NAME_NOT_SET: &str =
    "install_name_tool did not name the bundle's dynamic library";
#[cfg(target_os = "macos")]
pub(crate) const STRIP_FAILED: &str =
    "strip did not take the local symbols out of the bundle's binary";
pub(crate) const BUNDLE_NOT_READ: &str = "the bundle's binary could not be read";
pub(crate) const HOT_RELOAD_SHELL_VALIDATED: &str = "the bundle is a hot reload shell, a development build that loads the package's library: build it without --hot-reload to validate it";
pub(crate) const HOT_RELOAD_SHELL_NOT_WRITTEN: &str =
    "the hot reload shell's crate could not be written in the target folder";
pub(crate) const HOT_RELOAD_ADAPTER_MISSING: &str = "the package does not depend on the adapter crate a hot reload shell of its formats builds against";
pub(crate) const HOT_RELOAD_LIBRARY_MISSING: &str = "cargo built the package without the dynamic library a hot reload shell loads: make it a cdylib besides";
pub(crate) const BUNDLE_NOT_BUILT: &str =
    "the bundle is not built; run cargo plugframe bundle first";
pub(crate) const COMMAND_FAILED: &str = "a command failed";
pub(crate) const VST3_SDK_NOT_REMOVED: &str =
    "the VST3 SDK's unfinished checkout in the target folder could not be removed";
pub(crate) const VST3_VALIDATOR_FAILED: &str = "the VST3 bundle failed the VST3 validator";
pub(crate) const CLAP_VALIDATOR_FAILED: &str = "the CLAP bundle failed clap-validator";
pub(crate) const PLUGINVAL_FAILED: &str = "the plugin failed pluginval";
pub(crate) const PLUGINVAL_NOT_FETCHED: &str =
    "pluginval could not be downloaded from its GitHub release and unpacked into the target folder";
pub(crate) const PLUGINVAL_ARCHIVE_DIFFERS: &str =
    "the pluginval archive downloaded is not the one plugframe checked; its SHA-256 is";
#[cfg(target_os = "macos")]
pub(crate) const AU_METADATA_MISSING: &str =
    "the package's [package.metadata.plugframe.au] names no subtype, manufacturer and vendor";
pub(crate) const METADATA_FAILED: &str = "cargo metadata failed";
pub(crate) const GLUE_NOT_FOUND: &str = "the package does not depend on plugframe-glue, whose C++ the AU and the AAX plugin are built from";
pub(crate) const CMAKE_BUILD_NOT_REMOVED: &str =
    "the CMake build folder, configured from another plugframe-glue, could not be removed";
pub(crate) const VERSION_UNPACKED: &str = "the package's version is past what an AU's and an AAX plugin's version holds: a major version up to 65535, and a minor version and a patch up to 255 each";
#[cfg(target_os = "macos")]
pub(crate) const AU_NOT_BUILT: &str = "CMake did not build the AU";
#[cfg(target_os = "macos")]
pub(crate) const AU_BUNDLE_NOT_BUILT: &str = "the AU is not built; run cargo plugframe au first";
#[cfg(target_os = "macos")]
pub(crate) const AU_NOT_INSTALLED: &str =
    "the AU could not be installed in ~/Library/Audio/Plug-Ins/Components";
#[cfg(target_os = "macos")]
pub(crate) const AU_NOT_RECODED: &str =
    "the copy of the AU to validate could not be given the validation's codes";
#[cfg(target_os = "macos")]
pub(crate) const AU_COPY_NOT_REMOVED: &str = "the copy validated could not be removed, and hosts may find it in place of the release: remove it";
#[cfg(target_os = "macos")]
pub(crate) const AUVAL_FAILED: &str = "the AU failed auval";
pub(crate) const AAX_METADATA_MISSING: &str = "the package's [package.metadata.plugframe.aax] names no manufacturer, product, vendor and category";
pub(crate) const AAX_KEYS_REPLACED: &str = "[package.metadata.plugframe.aax.layouts] replaced these keys of [package.metadata.plugframe.aax]: give each layout's ids there, as mono = { insert = \"<mono id>\", audiosuite = \"<audiosuite-mono id>\" }, and remove the keys";
pub(crate) const AAX_LAYOUTS_MISSING: &str = "[package.metadata.plugframe.aax.layouts] gives no layout's ids: give the ids of each of the plugin's LAYOUTS, as stereo = { insert = \"<id>\" }";
pub(crate) const AAX_LAYOUT_UNKNOWN: &str = "[package.metadata.plugframe.aax.layouts] names a layout other than mono, stereo, lcr, quad, \"5.0\", \"5.1\", \"7.0\", \"7.1\", \"5.1.2\", \"5.1.4\", \"7.1.2\", \"7.1.4\", \"9.1.6\", \"7.0.2\", \"7.1.6\", ambisonics1, ambisonics2, ambisonics3 and ambisonics4, or a pair of two of them, input first, as \"mono-stereo\", the numbered ones and the pairs quoted, as TOML reads 5.1 unquoted as a table 5 with a key 1";
pub(crate) const AAX_INSERT_MISSING: &str =
    "[package.metadata.plugframe.aax.layouts] gives a layout no insert id";
pub(crate) const AAX_AUDIOSUITE_HALF: &str = "give each layout in [package.metadata.plugframe.aax.layouts] but the pairs an audiosuite id for a processing AudioSuite plugin, or none";
pub(crate) const AAX_PAIR_AUDIOSUITE: &str = "a pair in [package.metadata.plugframe.aax.layouts] is an insert only, with no AudioSuite plugin: give it no audiosuite id";
pub(crate) const AAX_PAIR_NOT_EFFECT: &str = "an instrument or a MIDI effect has no pair of another input than its output: give [package.metadata.plugframe.aax.layouts] only layouts";
pub(crate) const AAX_ANALYSIS_RENDERS_REMOVED: &str = "aax.analysis-renders is gone: an analysis AudioSuite plugin always renders through the processing, as the plugin's one AudioSuite plugin; remove the key";
pub(crate) const AAX_ANALYSIS_WITH_AUDIOSUITE: &str = "the analysis AudioSuite plugin (aax.analysis) is the plugin's one AudioSuite plugin, which renders through the processing too: give no layout an audiosuite id";
pub(crate) const AAX_CATEGORY_UNKNOWN: &str = "aax.category is none of effect, eq, dynamics, pitch-shift, reverb, delay, modulation, harmonic, noise-reduction, dither, sound-field, sw-generators, hw-generators and midi-effect";
pub(crate) const AAX_AUDIOSUITE_NOT_EFFECT: &str = "an instrument or a MIDI effect has no AudioSuite plugin, which processes clips of audio: give the layouts in [package.metadata.plugframe.aax.layouts] no audiosuite ids, and the plugin no aax.analysis";
pub(crate) const AAX_MULTI_MONO_NOT_BOOL: &str =
    "[package.metadata.plugframe.aax] multi-mono is neither true nor false";
pub(crate) const AAX_GROUP_PAGES_NOT_BOOL: &str =
    "[package.metadata.plugframe.aax] group-pages is neither true nor false";
pub(crate) const AAX_DISABLE_HANDLES_NOT_BOOL: &str =
    "[package.metadata.plugframe.aax] disable-handles is neither true nor false";
pub(crate) const AAX_HANDLES_WITHOUT_AUDIOSUITE: &str = "disable-handles turns off the processing AudioSuite plugin's handles, and the plugin has none: give its layouts audiosuite ids, or leave the key out (the analysis AudioSuite plugin renders without handles already)";
pub(crate) const AAX_ANALYSIS_REQUIRED_NOT_BOOL: &str =
    "[package.metadata.plugframe.aax] analysis-required is neither true nor false";
pub(crate) const AAX_REQUIRED_WITHOUT_ANALYSIS: &str = "analysis-required has Pro Tools run the analysis AudioSuite plugin's analysis before each render, and the plugin has none: give it an analysis id, or leave the key out";
pub(crate) const AAX_SDK_MISSING: &str = "no AAX SDK: download it from Avid's developer site, and pass its folder with --aax-sdk or AAX_SDK_DIR";
pub(crate) const AAX_NOT_BUILT: &str = "CMake did not build the AAX plugin";
#[cfg(target_os = "macos")]
pub(crate) const AAX_MINIMUM_UNKNOWN: &str =
    "vtool did not give the AAX binary's minimum macOS version";
#[cfg(target_os = "macos")]
pub(crate) const AAX_MINIMUM_NOT_SET: &str =
    "plutil did not set the AAX bundle's minimum macOS version";
pub(crate) const AAX_NOTICE_NOT_COPIED: &str =
    "the AAX SDK's notice could not be copied into the bundle";
#[cfg(test)]
pub(crate) const TEST_FOLDER_WRITTEN: &str = "the test's temporary folder can be written";
#[cfg(test)]
pub(crate) const TEST_CMAKE_RUNS: &str = "cmake runs";
#[cfg(all(test, target_os = "macos"))]
pub(crate) const TEST_PLUTIL_RUNS: &str = "plutil runs";
