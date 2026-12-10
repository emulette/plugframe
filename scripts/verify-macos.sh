#!/bin/sh
# macOS counterpart of verify-windows.ps1: installs plughost's command, which checks the bundles and is the helper the
# bundle tests load them with, builds the probe's bundles (the AU and, given the AAX SDK, the AAX among them) and the
# examples' and the template's VST3 and CLAP bundles, runs the format validators and `plughost check` on them, then
# every test, formatting, Clippy, documentation and dependency check. Stops at the first failure, and at a warning of
# `plughost check`.
#
# The format validators take the probe, which has every feature, and leave out the examples and the template, which
# take the same paths through the formats. `--examples` runs the format validators on the examples' and the template's
# bundles, and nothing else; the Maintenance workflow runs it before a release.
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
plughost_version=0.3.0
plughost=target/plughost/bin/plughost
check() {
    run python3 scripts/plughost_check.py "$plughost" "$@"
}
if ! $examples_only; then
    run cargo install --locked --quiet plughost-cli --version "$plughost_version" --root target/plughost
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
    # The AAX SDK is the developer's own download from Avid; without it the AAX builds are left out.
    if [ -n "${AAX_SDK_DIR:-}" ]; then
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-probe
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-analysis
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-ducker
        run cargo run --locked --package cargo-plugframe -- aax --package plugframe-example-lookahead
    else
        echo "AAX_SDK_DIR is unset: skipping the AAX builds"
    fi
fi
# The examples and the template, each package and its bundles' name: their VST3 and CLAP bundles, which their own tests
# load, checked, or with --examples validated.
for example in \
    "plugframe-example-gain:plugframe Gain" \
    "plugframe-example-meter:plugframe Meter" \
    "plugframe-example-lookahead:plugframe Lookahead" \
    "plugframe-example-analysis:plugframe Clips" \
    "plugframe-example-ducker:plugframe Ducker" \
    "plugframe-example-presets:plugframe Presets" \
    "plugframe-example-window:plugframe Window" \
    "plugframe-template:My Effect"; do
    package=${example%%:*}
    name=${example#*:}
    run cargo run --locked --package cargo-plugframe -- bundle --package "$package"
    if $examples_only; then
        run cargo run --locked --package cargo-plugframe -- validate --package "$package"
    else
        check "target/bundles/$name.vst3"
        check "target/bundles/$name.clap"
    fi
done
if $examples_only; then
    exit 0
fi
run cargo test --workspace --locked
run cargo fmt --all -- --check
run cargo clippy --workspace --all-targets --locked -- -D warnings
export RUSTDOCFLAGS='-D warnings'
run cargo doc --workspace --no-deps --locked
unset RUSTDOCFLAGS
run cargo deny --locked --all-features check licenses bans sources
