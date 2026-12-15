#!/bin/sh
# Moves plugframe to the version given in every file that names it, and opens that version's section of the changelog
# from what is under Unreleased, dated today. The links in the READMEs, the crate docs and llms.txt name the release's
# tag, so that crates.io and docs.rs keep showing the files of the version they describe. A new minor version also moves
# the versions a project made from a template depends on and installs; how to move to it is for you to write in the
# changelog. The templates keep versions of their own.
#
#   scripts/bump-version.sh 0.3.3
set -eu
cd "$(dirname "$0")/.."

if [ $# -ne 1 ] || ! printf '%s\n' "$1" | grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+'; then
    echo "usage: scripts/bump-version.sh X.Y.Z" >&2
    exit 2
fi
NEW=$1
OLD=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
if [ "$NEW" = "$OLD" ]; then
    echo "plugframe is already $NEW" >&2
    exit 1
fi
NEW_MINOR=${NEW%.*}
OLD_MINOR=${OLD%.*}
export NEW OLD NEW_MINOR OLD_MINOR

# The workspace's version and the exact versions its crates depend on each other at.
perl -pi -e 's/^version = "\Q$ENV{OLD}\E"$/version = "$ENV{NEW}"/;
    s/(path = "[^"]*", version = "=)\Q$ENV{OLD}\E"/$1$ENV{NEW}"/' Cargo.toml
cargo update --workspace --quiet

# Every other version these files name is plugframe's: the tag in links, docs.rs's versions and `cargo install`'s.
perl -pi -e 's/(?<![\d.])\Q$ENV{OLD}\E(?!\.?\d)/$ENV{NEW}/g' \
    README.md crates/*/README.md crates/plugframe/src/lib.rs llms.txt

if [ "$NEW_MINOR" != "$OLD_MINOR" ]; then
    perl -pi -e 's/(plugframe[-a-z0-9]* = ")\Q$ENV{OLD_MINOR}\E"/$1$ENV{NEW_MINOR}"/g;
        s/--version ~\Q$ENV{OLD_MINOR}\E(?!\.?\d)/--version ~$ENV{NEW_MINOR}/g' \
        README.md template/README.md template-instrument/README.md template/Cargo.toml \
        template-instrument/Cargo.toml template/.github/workflows/ci.yml crates/plugframe-glue/cpp/cargo-plugframe.cmake
    perl -pi -e 's/^set\(PF_LEAST_CARGO_PLUGFRAME .*\)$/set(PF_LEAST_CARGO_PLUGFRAME $ENV{NEW_MINOR}.0)/' \
        crates/plugframe-glue/cpp/cargo-plugframe.cmake
fi

# Unreleased becomes the new version's section, with an empty Unreleased above it, and the links follow.
DATE=$(date +%F)
export DATE
perl -pi -e 's/^## \[Unreleased\]$/## [Unreleased]\n\n## [$ENV{NEW}] - $ENV{DATE}/;
    s{^\[Unreleased\]: (.*)/compare/v.*\.\.\.HEAD$}{[Unreleased]: $1/compare/v$ENV{NEW}...HEAD\n[$ENV{NEW}]: $1/releases/tag/v$ENV{NEW}}' \
    CHANGELOG.md

echo "plugframe $OLD -> $NEW; check the changes with git diff"
