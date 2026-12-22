#!/bin/sh
# What CI runs on macOS, as CONTRIBUTING.md describes; stops at the first failure. `--examples` runs the format validators
# on the examples' and the templates' bundles, their AUs among them, and nothing else. `scripts/packages.txt` lists the
# packages and what is done with each.
#
# The format validators take the probes, each of which takes its own path through the formats, an effect's with every
# feature, an instrument's, a MIDI effect's and a MIDI-controlled effect's, and leave the examples and the templates,
# which take the same paths, to `--examples`. The templates are otherwise left to the check of the packaged crates,
# which builds them from them and checks their bundles.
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
# The plughost the bundle tests use, as Cargo.lock pins it; its helpers must be of the same version.
plughost_version=$(sed -n '/^name = "plughost"$/{n;s/^version = "\(.*\)"/\1/p;}' Cargo.lock)
if [ -z "$plughost_version" ]; then
    echo "Cargo.lock names no version of plughost" >&2
    exit 1
fi
plughost=target/plughost/bin/plughost
check() {
    run "$plughost" check "$@"
}
# The binaries of a plugin's bundles as `cargo plugframe` builds them: the VST3 and CLAP binary exports the formats'
# entry points alone, the AU's its factory alone and the AAX's the ACF entry points alone, and none holds the path of
# the workspace, of cargo's home folder or of the AAX SDK: no string of a development build's, nor the install name of
# its VST3 and CLAP binary, and no byte of a release build's.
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
# `$1` is the bundles' name and `$2` the check of their paths. The AAX is left out where it was not built.
hygienic() {
    name=$1
    echo "> the exports and paths of $name's binaries"
    for bundle in "target/bundles/$name.vst3" "target/bundles/$name.clap"; do
        exports "$bundle" _GetPluginFactory _bundleEntry _bundleExit _clap_entry
        "$2" "$bundle"
    done
    exports "target/bundles/$name.component" _PF_AUFactory
    "$2" "target/bundles/$name.component"
    if [ -n "${AAX_SDK_DIR:-}" ]; then
        bundle="target/bundles/$name.aaxplugin"
        exports "$bundle" _ACFCanUnloadNow _ACFGetClassFactory _ACFGetSDKVersion _ACFRegisterComponent \
            _ACFRegisterPlugin _ACFShutdown _ACFStartup
        "$2" "$bundle"
    fi
}
# Calls `$1` with the package, the bundles' name and the words of each line of scripts/packages.txt.
each_package() {
    while IFS=: read -r package name words <&3; do
        case "$package" in
            "" | "#"*) continue ;;
        esac
        "$1" "$package" "$name" " $words "
    done 3< scripts/packages.txt
}
has() {
    case "$1" in
        *" $2 "*) return 0 ;;
    esac
    return 1
}
probe() {
    has "$3" probe || return 0
    run cargo run --locked --package cargo-plugframe -- bundle --package "$1"
    run cargo run --locked --package cargo-plugframe -- validate --package "$1"
    run cargo run --locked --package cargo-plugframe -- au --package "$1"
    run cargo run --locked --package cargo-plugframe -- validate-au --package "$1"
}
aax() {
    has "$3" aax || return 0
    run cargo run --locked --package cargo-plugframe -- aax --package "$1"
}
# The examples' VST3 and CLAP bundles, which their own tests load, and those no test loads checked with their AUs; or
# with --examples the examples' and the templates' bundles, AUs among them, validated.
example() {
    if has "$3" template; then
        $examples_only || return 0
    elif ! has "$3" example; then
        return 0
    fi
    run cargo run --locked --package cargo-plugframe -- bundle --package "$1"
    if $examples_only; then
        run cargo run --locked --package cargo-plugframe -- au --package "$1"
        run cargo run --locked --package cargo-plugframe -- validate --package "$1"
        run cargo run --locked --package cargo-plugframe -- validate-au --package "$1"
        return 0
    fi
    has "$3" tested && return 0
    run cargo run --locked --package cargo-plugframe -- au --package "$1"
    check "target/bundles/$2.vst3"
    check "target/bundles/$2.clap"
    check "target/bundles/$2.component"
}
if ! $examples_only; then
    # The checks that take seconds, first.
    run cargo fmt --all -- --check
    run cargo deny --locked --all-features check licenses bans sources
    run cargo install --locked --quiet plughost-cli --version "$plughost_version" --root target/plughost
    each_package probe
    # The AAX SDK is the developer's own download from Avid; without it the AAX builds are left out.
    if [ -n "${AAX_SDK_DIR:-}" ]; then
        each_package aax
    else
        echo "AAX_SDK_DIR is unset: skipping the AAX builds"
    fi
    hygienic "plugframe Probe" no_paths
fi
each_package example
if $examples_only; then
    exit 0
fi
# A release build of an example's bundles, AAX among them given the SDK, as a plugin ships them.
run cargo run --locked --package cargo-plugframe -- bundle --release --package plugframe-example-gain
run cargo run --locked --package cargo-plugframe -- au --release --package plugframe-example-gain
check "target/bundles/plugframe Gain.vst3"
check "target/bundles/plugframe Gain.clap"
check "target/bundles/plugframe Gain.component"
if [ -n "${AAX_SDK_DIR:-}" ]; then
    run cargo run --locked --package cargo-plugframe -- aax --release --package plugframe-example-gain
fi
hygienic "plugframe Gain" no_bytes_of_paths
run cargo test --workspace --locked
run cargo clippy --workspace --all-targets --locked -- -D warnings
export RUSTDOCFLAGS='-D warnings'
run cargo doc --workspace --no-deps --locked
