#!/bin/sh
# Checks the formatting and the dependencies, installs plughost's command, which checks the bundles and is the helper
# the bundle tests load them with, builds the probes' bundles (the AU and, given the AAX SDK, the AAX among them) and the
# examples' VST3, CLAP and AU bundles, runs the format validators on the probes' and `plughost check` on all of them,
# checks the exports, local symbols and paths of their binaries, builds the editor without egui's fonts, then every test,
# Clippy and documentation check. Stops at the first failure, and at a warning of `plughost check`.
#
# The format validators take the probes, each of which takes its own path through the formats, an effect's with every
# feature, an instrument's, a MIDI effect's and a MIDI-controlled effect's, and leave out the examples and the
# templates, which take the same paths. The templates are left to the check of the packaged crates, which builds them
# from them and checks their bundles, their AUs among them. `--examples` runs the format validators on the examples'
# and the templates' bundles, their AUs among them, and nothing else: the local check before a release.
set -eu
examples_only=false
case "${1-}" in
    "") ;;
    --examples) examples_only=true ;;
    *)
        echo "usage: $0 [--examples]" >&2
        exit 2
        ;;
esac
root=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$root"
run() {
    echo "> $*"
    "$@"
}
# The plughost the bundle tests use; its helpers must be of the same version.
plughost_version=0.4.0
plughost=target/plughost/bin/plughost
# A warning on plugframe's own bundles, as output that goes on after the tail the plugin reports, is a defect.
check() {
    run "$plughost" check --strict "$@"
}
# The binaries of a plugin's bundles as `cargo plugframe` builds them: the VST3 and CLAP binary exports the formats'
# entry points alone, the AU's its factory alone and the AAX's the ACF entry points alone, and no string of theirs
# holds the path of the workspace or of cargo's home folder, nor the install name of the VST3 and CLAP binary. Built
# for a release, no byte of theirs holds the paths either, and the AU's and the AAX's have no local symbol, which a
# development build keeps for a debugger with its debug map.
cargo_home=${CARGO_HOME:-$HOME/.cargo}
# The folders whose paths no binary is to hold, as rustc and CMake are given them and with their links followed.
set -- "$root" "$(cd "$(dirname "$0")/.." && pwd)" "$cargo_home" "$(cd "$cargo_home" && pwd -P)"
if [ -n "${AAX_SDK_DIR:-}" ]; then
    set -- "$@" "$AAX_SDK_DIR" "$(cd "$AAX_SDK_DIR" && pwd -P)"
fi
folders=$(printf '%s\n' "$@")
binary() {
    base=${1##*/}
    file="$1/Contents/MacOS/${base%.*}"
    if [ ! -f "$file" ]; then
        echo "$1 has no binary $file" >&2
        exit 1
    fi
}
exports() {
    binary "$1"
    shift
    exported=$(nm -gU "$file" | awk '{ print $NF }' | sort | tr '\n' ' ')
    expected=$(printf '%s\n' "$@" | sort | tr '\n' ' ')
    if [ "$exported" != "$expected" ]; then
        echo "$file exports $exported, where it is to export $expected" >&2
        exit 1
    fi
}
no_locals() {
    binary "$1"
    nm -U "$file" > target/symbols.txt
    locals=$(awk '$2 ~ /^[a-z]$/' target/symbols.txt | wc -l | tr -d ' ')
    if [ "$locals" != 0 ]; then
        echo "$file has $locals local symbols" >&2
        exit 1
    fi
}
no_paths() {
    binary "$1"
    strings -a "$file" > target/strings.txt
    otool -D "$file" | tail -n +2 >> target/strings.txt
    if printf '%s\n' "$folders" | grep -qFf - target/strings.txt; then
        echo "$file holds the path of the workspace, of cargo's home folder or of the AAX SDK" >&2
        exit 1
    fi
}
no_bytes_of_paths() {
    binary "$1"
    if printf '%s\n' "$folders" | LC_ALL=C grep -aqFf - "$file"; then
        echo "$file holds the path of the workspace, of cargo's home folder or of the AAX SDK" >&2
        exit 1
    fi
}
hygienic() {
    name=$1
    echo "> the exports and paths of $name's binaries"
    for bundle in "target/bundles/$name.vst3" "target/bundles/$name.clap"; do
        exports "$bundle" _GetPluginFactory _bundleEntry _bundleExit _clap_entry
        no_paths "$bundle"
    done
    if [ "${2-}" != --no-au ]; then
        exports "target/bundles/$name.component" _PF_AUFactory
        no_paths "target/bundles/$name.component"
    fi
}
if ! $examples_only; then
    # The checks that take seconds, first.
    run cargo fmt --all -- --check
    run cargo deny --locked --all-features check licenses bans sources
    run cargo install --locked --quiet plughost-cli --version "$plughost_version" --root target/plughost
    # The probe, which has every feature: every format and every check.
    probe="plugframe Probe"
    run cargo run --locked --package cargo-plugframe -- bundle --package plugframe-probe
    run cargo run --locked --package cargo-plugframe -- validate --package plugframe-probe
    check "target/bundles/$probe.vst3"
    check "target/bundles/$probe.clap"
    run cargo run --locked --package cargo-plugframe -- au --package plugframe-probe
    run cargo run --locked --package cargo-plugframe -- validate-au --package plugframe-probe
    check "target/bundles/$probe.component"
    hygienic "$probe"
    # The MIDI effect, instrument and MIDI-controlled effect probes, each package and its bundles' name.
    for other in \
        "plugframe-probe-midi:plugframe Probe MIDI" \
        "plugframe-probe-instrument:plugframe Probe Instrument" \
        "plugframe-probe-wide:plugframe Probe Wide"; do
        package=${other%%:*}
        name=${other#*:}
        run cargo run --locked --package cargo-plugframe -- bundle --package "$package"
        run cargo run --locked --package cargo-plugframe -- validate --package "$package"
        run cargo run --locked --package cargo-plugframe -- au --package "$package"
        run cargo run --locked --package cargo-plugframe -- validate-au --package "$package"
        check "target/bundles/$name.vst3"
        check "target/bundles/$name.clap"
        if [ "$package" = plugframe-probe-midi ]; then
            echo "plughost check asks a MIDI processor (aumi) for a main audio input, which it lacks: skipping its AU"
        else
            check "target/bundles/$name.component"
        fi
        hygienic "$name"
    done
    # The AAX SDK is the developer's own download from Avid; without it the AAX builds are left out.
    if [ -n "${AAX_SDK_DIR:-}" ]; then
        rm -rf target/bundles/*.aaxplugin
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-probe
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-probe-midi
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-probe-instrument
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-probe-wide
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-analysis
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-ducker
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-lookahead
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-synth
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-chords
        echo "> the exports and paths of the AAX binaries"
        for bundle in target/bundles/*.aaxplugin; do
            exports "$bundle" _ACFCanUnloadNow _ACFGetClassFactory _ACFGetSDKVersion _ACFRegisterComponent \
                _ACFRegisterPlugin _ACFShutdown _ACFStartup
            no_paths "$bundle"
        done
    else
        echo "AAX_SDK_DIR is unset: skipping the AAX builds"
    fi
fi
# The examples and the templates, each package and its bundles' name: their VST3 and CLAP bundles, which the examples'
# own tests load, and their AU, of the kind each manifest names, checked, the templates' left out, or with --examples
# validated.
for example in \
    "plugframe-example-gain:plugframe Gain" \
    "plugframe-example-meter:plugframe Meter" \
    "plugframe-example-lookahead:plugframe Lookahead" \
    "plugframe-example-analysis:plugframe Clips" \
    "plugframe-example-ducker:plugframe Ducker" \
    "plugframe-example-presets:plugframe Presets" \
    "plugframe-example-window:plugframe Window" \
    "plugframe-example-synth:plugframe Synth" \
    "plugframe-template:My Effect" \
    "plugframe-template-instrument:My Instrument"; do
    package=${example%%:*}
    name=${example#*:}
    case "$package" in
        plugframe-template*) $examples_only || continue ;;
    esac
    run cargo run --locked --package cargo-plugframe -- bundle --package "$package"
    if $examples_only; then
        run cargo run --locked --package cargo-plugframe -- validate --package "$package"
        run cargo run --locked --package cargo-plugframe -- au --package "$package"
        run cargo run --locked --package cargo-plugframe -- validate-au --package "$package"
    else
        check "target/bundles/$name.vst3"
        check "target/bundles/$name.clap"
        run cargo run --locked --package cargo-plugframe -- au --package "$package"
        check "target/bundles/$name.component"
    fi
    hygienic "$name"
done
# The MIDI effect: its VST3 and CLAP bundles, which its own tests load with the synth's and `plughost check` checks by
# the events they send, or with --examples those and its AU, a MIDI processor, validated.
run cargo run --locked --package cargo-plugframe -- bundle --package plugframe-example-chords
if ! $examples_only; then
    check "target/bundles/plugframe Chords.vst3"
    check "target/bundles/plugframe Chords.clap"
fi
if $examples_only; then
    run cargo run --locked --package cargo-plugframe -- validate --package plugframe-example-chords
    run cargo run --locked --package cargo-plugframe -- au --package plugframe-example-chords
    run cargo run --locked --package cargo-plugframe -- validate-au --package plugframe-example-chords
    exit 0
fi
hygienic "plugframe Chords" --no-au
# A release build of an example's bundles, AAX among them given the SDK, as a plugin ships them.
run cargo run --locked --package cargo-plugframe -- bundle --release --package plugframe-example-gain
run cargo run --locked --package cargo-plugframe -- au --release --package plugframe-example-gain
hygienic "plugframe Gain"
echo "> the bytes and local symbols of plugframe Gain's release binaries"
release_bundles="target/bundles/plugframe Gain.vst3:target/bundles/plugframe Gain.clap:target/bundles/plugframe Gain.component"
if [ -n "${AAX_SDK_DIR:-}" ]; then
    run cargo run --locked --package cargo-plugframe -- aax --release --package plugframe-example-gain
    release_bundles="$release_bundles:target/bundles/plugframe Gain.aaxplugin"
fi
old_ifs=$IFS
IFS=:
for bundle in $release_bundles; do
    IFS=$old_ifs
    no_bytes_of_paths "$bundle"
    case "$bundle" in
        *.component | *.aaxplugin) no_locals "$bundle" ;;
    esac
done
IFS=$old_ifs
# The editor without egui's fonts, as a plugin that sets its own builds it.
run cargo clippy --package plugframe-ui --no-default-features --all-targets --locked -- -D warnings
run cargo test --workspace --locked
run cargo clippy --workspace --all-targets --locked -- -D warnings
export RUSTDOCFLAGS='-D warnings'
run cargo doc --workspace --no-deps --locked
