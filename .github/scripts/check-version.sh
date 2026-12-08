#!/usr/bin/env bash
# Fails unless a package in the workspace has the given version, so a release
# tag cannot be pushed without the version bump in Cargo.toml.
#
#   .github/scripts/check-version.sh <version>
set -euo pipefail

want="${1:?usage: check-version.sh <version>}"
versions=$(cargo metadata --no-deps --format-version 1 |
  grep -o '"version":"[^"]*"' | cut -d'"' -f4 | sort -u)

if printf '%s\n' "$versions" | grep -qxF "$want"; then
  echo "tag version $want matches Cargo.toml"
else
  echo "error: the tag says $want, but the workspace versions are:" >&2
  printf '  %s\n' $versions >&2
  exit 1
fi
