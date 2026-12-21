#!/bin/sh
# Checks the formatting and the dependencies, installs plughost's command, which checks the bundles and is the
# helper the bundle tests load them with, builds the probes' bundles, their AUs among them, and the examples' VST3 and
# CLAP bundles, and the AUs of the examples no test of their own loads, and given the AAX SDK the AAX of the packages
# `scripts/packages.txt` marks `aax`, runs the format validators on the probes' and `plughost check` on the probes' and
# those examples', builds Gain in release, its AAX too given the SDK, checks the exports and paths of the probes', the
# AAX and that release build's binaries, and the local symbols of the release build's, builds
# the editor without egui's fonts, then every test, Clippy and documentation check. Stops at the first failure, and at
# a warning of `plughost check`. `scripts/packages.txt` lists the packages and what is done with each.
#
# The format validators take the probes, each of which takes its own path through the formats, an effect's with every
# feature, an instrument's, a MIDI effect's and a MIDI-controlled effect's, and leave out the examples and the
# templates, which take the same paths. The templates are left to the check of the packaged crates, which builds them
# from them and checks their bundles, their AUs among them. `--examples` runs the format validators on the examples'
# and the templates' bundles, their AUs among them, and nothing else: CI runs it when started by hand with `examples`,
# the check before a release.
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
# The AAX SDK supplies the property list. Its minimum system version must agree with the linked binary.
aax_minimum_macos() {
    binary "$1"
    minos=$(otool -l "$file" | awk '$1 == "minos" { print $2 }')
    declared=$(plutil -extract LSMinimumSystemVersion raw -o - "$1/Contents/Info.plist")
    if [ -z "$minos" ] || [ "$declared" != "$minos" ]; then
        echo "$1 declares minimum macOS $declared, but its binary requires $minos" >&2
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
    exports "target/bundles/$name.component" _PF_AUFactory
    no_paths "target/bundles/$name.component"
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
    check "target/bundles/$2.vst3"
    check "target/bundles/$2.clap"
    check "target/bundles/$2.component"
    hygienic "$2"
}
aax() {
    has "$3" aax || return 0
    run cargo run --locked --package cargo-plugframe -- aax --package "$1"
}
# The examples' VST3 and CLAP bundles, which their own tests load, and those no test loads checked with their AUs; or
# with --examples the examples' and the templates' bundles, AUs among them, validated. The probes' and the release
# build's binaries are the ones checked for exports and paths: the examples' are built the same way.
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
        rm -rf target/bundles/*.aaxplugin
        each_package aax
        echo "> the exports and paths of the AAX binaries"
        for bundle in target/bundles/*.aaxplugin; do
            aax_minimum_macos "$bundle"
            exports "$bundle" _ACFCanUnloadNow _ACFGetClassFactory _ACFGetSDKVersion _ACFRegisterComponent \
                _ACFRegisterPlugin _ACFShutdown _ACFStartup
            no_paths "$bundle"
        done
    else
        echo "AAX_SDK_DIR is unset: skipping the AAX builds"
    fi
fi
each_package example
if $examples_only; then
    exit 0
fi
# A release build of an example's bundles, AAX among them given the SDK, as a plugin ships them.
run cargo run --locked --package cargo-plugframe -- bundle --release --package plugframe-example-gain
run cargo run --locked --package cargo-plugframe -- au --release --package plugframe-example-gain
hygienic "plugframe Gain"
echo "> the bytes and local symbols of plugframe Gain's release binaries"
release_bundles="target/bundles/plugframe Gain.vst3:target/bundles/plugframe Gain.clap:target/bundles/plugframe Gain.component"
if [ -n "${AAX_SDK_DIR:-}" ]; then
    run cargo run --locked --package cargo-plugframe -- aax --release --package plugframe-example-gain
    aax_minimum_macos "target/bundles/plugframe Gain.aaxplugin"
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
