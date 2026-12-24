#!/usr/bin/env bash
# Prints the release date of the current stable Rust, for the names of the
# build caches: what another Rust version compiled is of no use.
set -euo pipefail

date=$(curl -fsSL --retry 5 https://static.rust-lang.org/dist/channel-rust-stable-date.txt)
[[ "$date" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || { echo "error: not a date: $date" >&2; exit 1; }
echo "$date"
