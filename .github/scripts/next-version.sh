#!/usr/bin/env bash
# Prints the version of the next automatic release (a push to main).
#
#   .github/scripts/next-version.sh
#
# The version in Cargo.toml is the floor: when it is above the newest release
# tag (someone bumped it on purpose, for a new minor or major version), it is
# used as it is. Otherwise the newest v<major>.<minor>.<patch> tag gets its
# patch number raised by one. Pre-release tags (with a hyphen) are ignored.
set -euo pipefail

cargo_version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\([0-9]*\.[0-9]*\.[0-9]*\)".*/\1/p' Cargo.toml | head -n 1)
if [ -z "$cargo_version" ]; then
  echo "error: no version under [workspace.package] in Cargo.toml" >&2
  exit 1
fi

latest=$(git ls-remote --tags --refs origin 'v*' | sed 's#.*refs/tags/v##' |
  grep -E '^[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -n 1 || true)

if [ -z "$latest" ]; then
  echo "$cargo_version"
elif [ "$(printf '%s\n%s\n' "$latest" "$cargo_version" | sort -V | tail -n 1)" = "$cargo_version" ] &&
  [ "$cargo_version" != "$latest" ]; then
  echo "$cargo_version"
else
  IFS=. read -r major minor patch <<<"$latest"
  echo "$major.$minor.$((patch + 1))"
fi
