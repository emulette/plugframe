#!/bin/sh
# macOS counterpart of verify-windows.ps1: installs plughost's command, which checks the bundles and is the helper the
# bundle tests load them with, builds the probes' bundles (the AU and, given the AAX SDK, the AAX among them) and the
# examples' and the templates' VST3, CLAP and AU bundles, runs the format validators and `plughost check` on them,
# builds the editor without egui's fonts, then every test, formatting, Clippy, documentation and dependency check. Stops
# at the first failure, and at a warning of `plughost check`.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
run() {
    echo "> $*"
    "$@"
}
# The plughost the bundle tests use; its helpers must be of the same version.
plughost_version=0.3.1
plughost=target/plughost/bin/plughost
run cargo install --locked --quiet plughost-cli --version "$plughost_version" --root target/plughost
check() {
    run python3 scripts/plughost_check.py "$plughost" "$@"
}
# The states the probe's 0.1.0 saved, which each format's check restores into the probe.
states=tools/probe/tests/it/states/0.1.0
# The probe, which has every feature: every format and every check.
probe="plugframe Probe"
run cargo run --locked --package cargo-plugframe -- bundle --package plugframe-probe
run cargo run --locked --package cargo-plugframe -- validate --package plugframe-probe
check --state "$states/vst3.state" "target/bundles/$probe.vst3"
check --state "$states/clap.state" "target/bundles/$probe.clap"
run cargo run --locked --package cargo-plugframe -- au --package plugframe-probe
run cargo run --locked --package cargo-plugframe -- validate-au --package plugframe-probe
check --state "$states/au.state" "target/bundles/$probe.component"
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
    if [ "$package" = plugframe-probe-midi ]; then
        echo "plughost check asks for stereo main buses, which the VST3 and the CLAP plugin have none of, and for a stereo main input, which the AU, a MIDI processor (aumi), lacks: skipping it for $name"
    else
        check "target/bundles/$name.vst3"
        check "target/bundles/$name.clap"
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
# The examples and the templates, each package and its bundles' name: their VST3 and CLAP bundles, validated and
# checked, which their own tests load, and their AU, of the kind each manifest names, validated and checked.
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
    run cargo run --locked --package cargo-plugframe -- bundle --package "$package"
    run cargo run --locked --package cargo-plugframe -- validate --package "$package"
    check "target/bundles/$name.vst3"
    check "target/bundles/$name.clap"
    run cargo run --locked --package cargo-plugframe -- au --package "$package"
    run cargo run --locked --package cargo-plugframe -- validate-au --package "$package"
    check "target/bundles/$name.component"
done
# The MIDI effect, which has no audio for `plughost check` to process: its bundles and its AU, a MIDI processor,
# validated; its own tests load its VST3 and CLAP bundles with the synth's.
run cargo run --locked --package cargo-plugframe -- bundle --package plugframe-example-chords
run cargo run --locked --package cargo-plugframe -- validate --package plugframe-example-chords
run cargo run --locked --package cargo-plugframe -- au --package plugframe-example-chords
run cargo run --locked --package cargo-plugframe -- validate-au --package plugframe-example-chords
# The editor without egui's fonts, as a plugin that sets its own builds it.
run cargo clippy --package plugframe-ui --no-default-features --all-targets --locked -- -D warnings
run cargo test --workspace --locked
run cargo fmt --all -- --check
run cargo clippy --workspace --all-targets --locked -- -D warnings
export RUSTDOCFLAGS='-D warnings'
run cargo doc --workspace --no-deps --locked
unset RUSTDOCFLAGS
run cargo deny --locked --all-features check licenses bans sources
