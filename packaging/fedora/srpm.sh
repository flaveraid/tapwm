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
# Anything but a release counts as newer than the release, and older than the next one.
if [ "$(git tag --points-at HEAD --list "v$version")" = "" ]; then
    version="$version^$(TZ=UTC git log -1 --date=format-local:%Y%m%d%H%M%S --format=%cd.g%h)"
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git archive --prefix="tapwm-$version/" -o "$work/tapwm-$version.tar.gz" HEAD

mkdir "$work/source"
git archive HEAD | tar -x -C "$work/source"
(cd "$work/source" && cargo vendor --locked --versioned-dirs vendor >/dev/null)
tar -C "$work/source" --zstd -cf "$work/tapwm-$version-vendor.tar.zst" vendor

sed "s/^Version: .*/Version:        $version/" packaging/fedora/tapwm.spec >"$work/tapwm.spec"
mkdir -p "$out"
rpmbuild -bs --define "_sourcedir $work" --define "_srcrpmdir $out" "$work/tapwm.spec"
