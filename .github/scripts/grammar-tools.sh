#!/usr/bin/env bash
# Sees to it that there is a clang that compiles the tree-sitter grammars to
# WebAssembly (crates/nex-syntax/build.rs): version 17 or later, with wasm32.
# The Windows runners and ubuntu-latest have one. Ubuntu 22.04 has none that
# is new enough, and Apple's knows no wasm32.
#
#   .github/scripts/grammar-tools.sh
#
# The linker comes with Rust. The paths looked at here are those of build.rs.
set -euo pipefail

version=20
probe=$(mktemp -d)
trap 'rm -rf "$probe"' EXIT
echo 'int f(void) { return 0; }' > "$probe/a.c"

works() {
  "$1" --target=wasm32-unknown-unknown -mllvm -wasm-disable-fix-irreducible-control-flow-pass \
    -c "$probe/a.c" -o "$probe/a.o" >/dev/null 2>&1
}

find_clang() {
  local c
  for c in clang clang-{24..17} "C:/Program Files/LLVM/bin/clang.exe" \
    /opt/homebrew/opt/llvm{,@{24..17}}/bin/clang /usr/local/opt/llvm{,@{24..17}}/bin/clang; do
    if works "$c"; then
      echo "grammar-tools.sh: $c"
      return 0
    fi
  done
  return 1
}

find_clang && exit 0
case "$(uname -s)" in
  Darwin)
    brew install --quiet "llvm@$version"
    ;;
  Linux)
    # LLVM's own packages, whose key has to be the one we know
    key=$probe/key.asc
    curl -fsSL --retry 5 https://apt.llvm.org/llvm-snapshot.gpg.key -o "$key"
    found=$(gpg --show-keys --with-colons "$key" | awk -F: '$1 == "fpr" { print $10; exit }')
    if [ "$found" != 6084F3CF814B57C1CF12EFD515CF4D18AF4F7421 ]; then
      echo "::error::apt.llvm.org has another key: $found"
      exit 1
    fi
    . /etc/os-release
    sudo install -m 644 "$key" /etc/apt/keyrings/llvm.asc
    echo "deb [signed-by=/etc/apt/keyrings/llvm.asc] https://apt.llvm.org/$VERSION_CODENAME/ llvm-toolchain-$VERSION_CODENAME-$version main" |
      sudo tee /etc/apt/sources.list.d/llvm.list >/dev/null
    sudo apt-get update
    sudo apt-get install -y --no-install-recommends "clang-$version"
    ;;
esac
find_clang || { echo "::error::no clang that compiles for wasm32"; exit 1; }
