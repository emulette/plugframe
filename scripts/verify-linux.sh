#!/bin/sh
# What CI runs on Linux, as CONTRIBUTING.md describes; stops at the first failure. `scripts/packages.txt` lists the
# packages and what is done with each. The tests of the editor take an X11 display and work its pointer and keys.
set -eu
# No session bus, over which an input method of the desktop's would take the keys the editor's tests strike.
export DBUS_SESSION_BUS_ADDRESS=disabled:
root=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$root"
# The folder the bundles are looked for in below and by their tests, whatever target folder is configured.
export CARGO_TARGET_DIR="$root/target"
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
cargo_home=${CARGO_HOME:-$HOME/.cargo}
# The folders whose paths no release binary is to hold, as rustc is given them and with their links followed.
folders=$(printf '%s\n' "$root" "$(cd "$(dirname "$0")/.." && pwd)" "$cargo_home" "$(cd "$cargo_home" && pwd -P)")
# The library of the VST3 and CLAP bundles named `$1`, which exports the formats' entry points alone. `$2` is a check
# of each library more.
hygienic() {
    echo "> the exports and paths of $1's binaries"
    for file in "target/bundles/$1.vst3/Contents/$(uname -m)-linux/$1.so" "target/bundles/$1.clap"; do
        if [ ! -f "$file" ]; then
            echo "$file is not built" >&2
            exit 1
        fi
        exported=$(nm -D --defined-only "$file" | awk '{ print $NF }' | sort | tr '\n' ' ')
        expected=$(printf '%s\n' GetPluginFactory ModuleEntry ModuleExit clap_entry | sort | tr '\n' ' ')
        if [ "$exported" != "$expected" ]; then
            echo "$file exports $exported, where it is to export $expected" >&2
            exit 1
        fi
        "$2" "$file"
    done
}
# A development build's debug information, which Linux keeps in the library, names the machine's folders.
any_paths() {
    :
}
no_bytes_of_paths() {
    if printf '%s\n' "$folders" | LC_ALL=C grep -aqFf - "$1"; then
        echo "$1 holds the path of the workspace or of cargo's home folder" >&2
        exit 1
    fi
}
# A release build's library has the symbols of its exports alone, which `nm` lists with `-D`.
shipped() {
    no_bytes_of_paths "$1"
    if [ -n "$(nm "$1" 2>/dev/null)" ]; then
        echo "$1 has local symbols" >&2
        exit 1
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
}
presets() {
    has "$3" presets || return 0
    run cargo run --locked --package cargo-plugframe -- presets --package "$1"
}
# The examples' bundles, which their own tests load, and those no test loads checked.
example() {
    has "$3" example || return 0
    run cargo run --locked --package cargo-plugframe -- bundle --package "$1"
    has "$3" tested && return 0
    check "target/bundles/$2.vst3"
    check "target/bundles/$2.clap"
}
run cargo install --locked --quiet plughost-cli --version "$plughost_version" --root target/plughost
each_package probe
hygienic "plugframe Probe" any_paths
each_package example
each_package presets
# A release build of an example's bundles, as a plugin ships them.
run cargo run --locked --package cargo-plugframe -- bundle --release --package plugframe-example-gain
check "target/bundles/plugframe Gain.vst3"
check "target/bundles/plugframe Gain.clap"
hygienic "plugframe Gain" shipped
run cargo test --workspace --locked
run cargo clippy --workspace --all-targets --locked -- -D warnings
export RUSTDOCFLAGS='-D warnings'
run cargo doc --workspace --no-deps --locked
