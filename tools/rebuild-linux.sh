#!/usr/bin/env bash
# Builds the Linux packages of a release again and compares them with those of
# the release (docs/RELEASING.md, "Build a release again").
# tools/sign-release.ps1 -Rebuild and .github/workflows/rebuild.yml run it.
#
#   docker run --rm -v <folder>:/rebuild ubuntu:22.04 bash /rebuild/rebuild-linux.sh <version>
#
# It changes the system it runs on, so run it only in a container. The folder
# has this script, rebuild.py, source.tar (git archive of the release),
# build.json (what the release says it was compiled with) and packages/, with
# the packages of the release, and the .profile.xz it was optimized with, if it
# was. It takes nothing else from the release, and runs
# nothing of it. Everything else comes from Ubuntu, from rust-lang.org and from
# where Cargo.lock says, with the checksums there.
#
# It ends with 0 when the packages have the same files, 1 when they do not and
# 2 when they could not be built.
set -euo pipefail
trap 'exit 2' ERR
version="${1:?usage: rebuild-linux.sh <version>}"
here=/rebuild
if [ ! -f /.dockerenv ]; then echo "error: run this in a container" >&2; exit 2; fi

# As on GitHub's machines: the program has the paths of its code in it.
export HOME=/home/runner DEBIAN_FRONTEND=noninteractive
export CARGO_HOME="$HOME/.cargo" RUSTUP_HOME="$HOME/.rustup"

echo "== Installing what it takes"
# the same packages as in release.yml
apt-get update -q >/dev/null
apt-get install -yq ca-certificates curl git build-essential cmake pkg-config python3 \
  libgtk-3-dev libxkbcommon-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev \
  libxcb-xfixes0-dev libssl-dev squashfs-tools gnupg sudo >/dev/null

settings="$(python3 -I "$here/rebuild.py" values "$here/build.json" linux-x64 "$here/packages")"
eval "$settings"
# shellcheck disable=SC2154 # from the line above
[[ "$rust" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && "$folder" =~ ^/home/runner/work/[A-Za-z0-9._/-]+$ ]]
curl --proto '=https' --tlsv1.2 -sSf --retry 5 https://sh.rustup.rs |
  sh -s -- -y --profile minimal --default-toolchain "$rust" >/dev/null 2>&1
export PATH="$CARGO_HOME/bin:$PATH" CARGO_INCREMENTAL=0
# shellcheck disable=SC2154
# (not grep -q: it would end rustc early, which pipefail takes for a failure)
if ! rustc -Vv | grep "^commit-hash: $rust_commit\$" >/dev/null; then
  echo "error: this Rust $rust is not the one of the release" >&2
  exit 2
fi
# shellcheck disable=SC2154
if [ "$(cc --version | head -n 1)" != "$compiler" ]; then
  echo "Note: the release was compiled with $compiler, and this is $(cc --version | head -n 1). The C code may differ."
fi

echo "== Building NotepadEX $version. This takes 20 minutes to an hour."
mkdir -p "$folder"
tar -xf "$here/source.tar" -C "$folder"
cd "$folder"
.github/scripts/stamp-version.sh "$version"
if [ -f .github/scripts/grammar-tools.sh ]; then
  .github/scripts/grammar-tools.sh
  export NOTEPADEX_GRAMMARS=wasm
fi
.github/scripts/build-fence.sh > /dev/null
export NOTEPADEX_FENCE="$PWD/target/fence"
if [ -f bench/train.py ]; then
  # with the same profile as the release, which has it as a file
  target=x86_64-unknown-linux-gnu
  python3 -I "$here/rebuild.py" profile "$here/build.json" linux-x64 "$here" "target/profile/$target.profdata"
  python3 bench/train.py build -p notepadex -p nex-profile
  mkdir -p target/release
  cp "target/$target/release/"{notepadex,nex-names} target/release/
else
  cargo build --release --locked -p notepadex -p nex-profile
fi
.github/scripts/package-linux.sh "$version" >/dev/null

echo "== Comparing"
trap - ERR
python3 -I "$here/rebuild.py" compare "$here/packages" dist
