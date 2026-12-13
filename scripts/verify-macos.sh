#!/bin/sh
# macOS counterpart of verify-windows.ps1: installs plughost's command, which checks the bundles and is the helper the
# bundle tests load them with, builds the probes' bundles (the AU and, given the AAX SDK, the AAX among them) and the
# examples' VST3, CLAP and AU bundles, runs the format validators on the probes' and `plughost check` on all of them,
# builds the editor without egui's fonts, then every test, formatting, Clippy, documentation and dependency check. Stops
# at the first failure, and at a warning of `plughost check`.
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
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
run() {
    echo "> $*"
    "$@"
}
# The plughost the bundle tests use; its helpers must be of the same version.
plughost_version=0.4.0
plughost=target/plughost/bin/plughost
check() {
    run python3 scripts/plughost_check.py "$plughost" "$@"
}
if ! $examples_only; then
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
            echo "plughost check asks a MIDI processor (aumi) for a main audio bus, which it lacks: skipping its AU"
        else
            check "target/bundles/$name.component"
        fi
    done
    # The AAX SDK is the developer's own download from Avid; without it the AAX builds are left out.
    if [ -n "${AAX_SDK_DIR:-}" ]; then
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-probe
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-probe-midi
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-probe-instrument
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-probe-wide
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-analysis
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-ducker
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-lookahead
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-synth
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-chords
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
# The editor without egui's fonts, as a plugin that sets its own builds it.
run cargo clippy --package plugframe-ui --no-default-features --all-targets --locked -- -D warnings
run cargo test --workspace --locked
run cargo fmt --all -- --check
run cargo clippy --workspace --all-targets --locked -- -D warnings
export RUSTDOCFLAGS='-D warnings'
run cargo doc --workspace --no-deps --locked
unset RUSTDOCFLAGS
run cargo deny --locked --all-features check licenses bans sources
