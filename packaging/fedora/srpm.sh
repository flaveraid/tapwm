#!/bin/sh
# Packs the last commit into a source package for Fedora. Needs cargo, git, rpm-build and
# zstd, and the network for the Rust libraries. See docs/packaging.md.
#
# Usage: packaging/fedora/srpm.sh [FOLDER FOR THE PACKAGE]
set -eu

out=$(realpath -m "${1:-.}")
cd "$(dirname "$0")/../.."
root=$PWD

# Copr runs this as root on files of another user, which git refuses otherwise.
git() { command git -c safe.directory="$root" "$@"; }

version=$(git show HEAD:Cargo.toml | sed -n 's/^version = "\(.*\)"$/\1/p' | head -n 1)
# Before the release of that version, "~" makes a build older than the release. After it, "^"
# makes one newer than that, and still older than the next.
git fetch --quiet --tags origin || echo "Going by the release tags that are here already" >&2
if [ -z "$(git tag --points-at HEAD --list "v$version")" ]; then
    if [ -z "$(git tag --list "v$version")" ]; then after="~"; else after="^"; fi
    version="$version$after$(TZ=UTC git log -1 --date=format-local:%Y%m%d%H%M%S --format=%cd.g%h)"
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git archive --prefix="tapwm-$version/" -o "$work/tapwm-$version.tar.gz" HEAD

mkdir "$work/source"
git archive HEAD | tar -x -C "$work/source"
(cd "$work/source" && cargo vendor --locked --versioned-dirs vendor >"$work/vendor.toml")
# Fedora's macros only point crates.io at the vendor folder. Libraries from git need it too.
sed -n '/^\[source\."git+/,/^$/p' "$work/vendor.toml" >"$work/source/vendor/git-sources.toml"
tar -C "$work/source" --zstd -cf "$work/tapwm-$version-vendor.tar.zst" vendor

sed "s/^Version: .*/Version:        $version/" packaging/fedora/tapwm.spec >"$work/tapwm.spec"
mkdir -p "$out"
rpmbuild -bs --define "_sourcedir $work" --define "_srcrpmdir $out" "$work/tapwm.spec"
