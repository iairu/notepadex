#!/usr/bin/env bash
# Writes <version> into [workspace.package] in Cargo.toml and into the
# workspace's own packages in Cargo.lock, so the program built for an
# automatic release reports the release's version and --locked builds still
# work. Only the CI checkout changes; nothing is committed.
#
#   .github/scripts/stamp-version.sh <version>
set -euo pipefail

version="${1:?usage: stamp-version.sh <version>}"
old=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)".*/\1/p' Cargo.toml | head -n 1)
sed -i.bak '/^\[workspace.package\]/,/^\[/s/^version = ".*"/version = "'"$version"'"/' Cargo.toml
rm -f Cargo.toml.bak

# In Cargo.lock the workspace's packages are the ones without a "source".
awk -v old="$old" -v new="$version" '
  function flush() { if (n) { for (i = 1; i <= n; i++) { if (!src && buf[i] == "version = \"" old "\"") buf[i] = "version = \"" new "\""; print buf[i] } } n = 0; src = 0 }
  /^\[\[package\]\]$/ { flush() }
  { buf[++n] = $0; if ($0 ~ /^source = /) src = 1 }
  END { flush() }
' Cargo.lock > Cargo.lock.new
mv Cargo.lock.new Cargo.lock

.github/scripts/check-version.sh "$version"
