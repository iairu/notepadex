#!/usr/bin/env bash
# Builds the program that keeps up Restricted Mode on servers, in WSL and in
# dev containers (crates/nex-fence/src/there.rs), for Linux on x64 and ARM64,
# and has the builds of NotepadEX after this one take it in.
#
#   .github/scripts/build-fence.sh
#
# It runs on every system: Rust brings the linker and the C library (musl)
# for both. The program needs nothing of the system it runs on.
set -euo pipefail

cd "$(dirname "$0")/../.."
out="$PWD/target/fence"
if command -v cygpath >/dev/null; then out="$(cygpath -m "$out")"; fi
mkdir -p "$out"

export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
for pair in x64:x86_64 arm64:aarch64; do
  target="${pair#*:}-unknown-linux-musl"
  rustup target add "$target"
  # (not itself: it would have to be there first)
  env -u NOTEPADEX_FENCE cargo build --locked -p nex-fence --bin nex-fence-there \
    --profile there --target "$target"
  cp "${CARGO_TARGET_DIR:-target}/$target/there/nex-fence-there" "$out/linux-${pair%%:*}"
done
ls -l "$out"

if [ -n "${GITHUB_ENV:-}" ]; then
  echo "NOTEPADEX_FENCE=$out" >> "$GITHUB_ENV"
fi
