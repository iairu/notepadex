#!/usr/bin/env bash
# Downloads a package of the newest release before <version> that has one, to
# try the update from it (installer/test/real_app.py), and prints its path.
#
#   .github/scripts/release-before.sh <version> <end of the file name> <folder>
#   .github/scripts/release-before.sh 0.7.0 -windows-x64.msi target/before
#
# Needs GH_TOKEN with contents: read.
set -euo pipefail

version="${1:?usage: release-before.sh <version> <ending> <folder>}"
ending="${2:?usage: release-before.sh <version> <ending> <folder>}"
folder="${3:?usage: release-before.sh <version> <ending> <folder>}"
repo="${GITHUB_REPOSITORY:?}"

found=$(gh api "repos/$repo/releases?per_page=100" --jq \
  ".[] | select(.draft or .prerelease | not) | select(any(.assets[]; .name | endswith(\"$ending\"))) | .tag_name | ltrimstr(\"v\")")
# those before it: sorted with it, the ones above its line
before=$(printf '%s\n' "$found" "$version" | sort -Vu | sed "/^${version//./\\.}\$/,\$d" | tail -n 1)
if [ -z "$before" ]; then
  echo "error: no release before $version has a *$ending" >&2
  exit 1
fi
url=$(gh api "repos/$repo/releases/tags/v$before" --jq \
  "[.assets[] | select(.name | endswith(\"$ending\"))][0].browser_download_url")
mkdir -p "$folder"
file="$folder/$(basename "$url")"
curl -fsSL --retry 5 -o "$file" "$url"
echo "$file"
