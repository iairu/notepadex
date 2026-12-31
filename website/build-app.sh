#!/usr/bin/env bash
# Builds the NotepadEX web app into dist/app/.
#
#   node build.mjs && bash build-app.sh
#
# The web app is the desktop program (crates/notepadex) compiled to
# WebAssembly, so it has what the desktop program has. This script compiles
# it, generates the JavaScript that loads it, and stamps the page and the
# service worker of static/app/ with the build.
#
# The production build on Vercel does not compile anything: it takes the web app
# of the release it offers, which the Release workflow made with this same script.
# Compiling it with full link-time optimization needs more than the 8 GB of
# Vercel's build machine. Previews are compiled there, with less optimization.
#
# It installs what is missing: the Rust toolchain (on Vercel's build machine)
# and the wasm-bindgen tool in the version Cargo.lock asks for.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/.." && pwd)"
out="$here/dist/app"
tools="${NOTEPADEX_TOOLS:-$here/.tools}"
target=wasm32-unknown-unknown
sum() { if command -v sha256sum >/dev/null 2>&1; then sha256sum; else shasum -a 256; fi; }

if [ ! -f "$out/index.html" ]; then
  echo "build-app.sh: run 'node build.mjs' first: $out/index.html is missing" >&2
  exit 1
fi

# ----- the released web app (production on Vercel) ------------------------------
# Puts the web app of the release that the website offers (build.mjs) into
# dist/app/. When build.mjs did not reach GitHub, that is the newest one: its
# version comes from the address that /releases/latest redirects to, which has
# no request limit.
released_app() {
  local releases=https://github.com/iairu/notepadex/releases tag name tmp
  if [ -s "$here/dist/downloads/latest/version.txt" ]; then
    tag="v$(cat "$here/dist/downloads/latest/version.txt")"
  else
    tag="$(curl -sSfL --retry 5 -o /dev/null -w '%{url_effective}' "$releases/latest")" || return 1
    tag="${tag##*/}"
  fi
  case "$tag" in v[0-9]*) ;; *) echo "build-app.sh: no release found" >&2; return 1 ;; esac
  name="NotepadEX-${tag#v}-web"
  tmp="$(mktemp -d)"
  curl -sSfL --retry 5 -o "$tmp/$name.zip" "$releases/download/$tag/$name.zip" || return 1
  curl -sSfL --retry 5 -o "$tmp/$name.zip.sha256" "$releases/download/$tag/$name.zip.sha256" || return 1
  (cd "$tmp" && sha256sum -c "$name.zip.sha256") || return 1
  if command -v unzip >/dev/null 2>&1; then
    unzip -q "$tmp/$name.zip" -d "$tmp" || return 1
  else
    python3 -m zipfile -e "$tmp/$name.zip" "$tmp" || return 1
  fi
  [ -f "$tmp/$name/index.html" ] && [ -f "$tmp/$name/notepadex_bg.wasm" ] || return 1
  rm -rf "$out"
  mv "$tmp/$name" "$out"
  rm -rf "$tmp"
  echo "build-app.sh: web app of the release $tag in $out"
}
if [ "${VERCEL_ENV:-}" = production ]; then
  if released_app; then exit 0; fi
  echo "build-app.sh: could not get the web app of the newest release; compiling it" >&2
fi
if [ -n "${VERCEL:-}" ]; then
  # Keeps the compiler within the memory of Vercel's build machine. The web
  # app gets larger, which does not matter in a preview.
  export CARGO_PROFILE_WEB_LTO=off CARGO_PROFILE_WEB_CODEGEN_UNITS=16
fi

# ----- Rust ------------------------------------------------------------------
if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
fi
if ! command -v cargo >/dev/null 2>&1; then
  echo "build-app.sh: installing the Rust toolchain"
  curl --proto '=https' --tlsv1.2 -sSf --retry 5 https://sh.rustup.rs |
    sh -s -- -y --profile minimal --default-toolchain stable --target "$target"
  . "$HOME/.cargo/env"
fi
# egui 0.38 needs Rust 1.95 or later. Vercel's build image comes with an
# older Rust, so bring it up to date when it is too old.
need_minor=95
have_minor="$(rustc --version | sed -E 's/^rustc 1\.([0-9]+).*/\1/')"
if [ "${have_minor:-0}" -lt "$need_minor" ]; then
  if command -v rustup >/dev/null 2>&1; then
    echo "build-app.sh: rustc 1.$have_minor is too old, updating the stable toolchain"
    rustup toolchain install stable --profile minimal --no-self-update >/dev/null
    rustup update stable --no-self-update >/dev/null
    export RUSTUP_TOOLCHAIN=stable
  else
    echo "build-app.sh: rustc 1.$have_minor is too old, installing the Rust toolchain"
    curl --proto '=https' --tlsv1.2 -sSf --retry 5 https://sh.rustup.rs |
      sh -s -- -y --no-modify-path --profile minimal --default-toolchain stable --target "$target"
    export PATH="$HOME/.cargo/bin:$PATH"
    export RUSTUP_TOOLCHAIN=stable
  fi
  echo "build-app.sh: using $(rustc --version)"
fi
if command -v rustup >/dev/null 2>&1; then
  rustup target add "$target" >/dev/null
fi

# ----- clang ------------------------------------------------------------------
# The tree-sitter grammars are C, and cc-rs compiles C for wasm32 only with
# clang (gcc has no wasm target). The grammars that the app fetches on demand
# are linked with wasm-ld (lld).
#
# build-grammars.mjs turns off LLVM's pass that fixes irreducible control
# flow for the generated parsers (-mllvm
# -wasm-disable-fix-irreducible-control-flow-pass): with it, Fortran's parser
# alone needs about 14 GB, more than Vercel's 8 GB build machine. clang 15,
# the plain `clang` of Vercel's build image (Amazon Linux 2023), does not
# know that option, so there the script installs a newer versioned clang
# (clang18 to clang22 are in Amazon Linux 2023) and puts it first in PATH.
clang_ok() {
  command -v "${1:-clang}" >/dev/null 2>&1 && command -v wasm-ld >/dev/null 2>&1 &&
    printf 'int f(void) { return 0; }\n' |
      "${1:-clang}" --target=wasm32-unknown-unknown -mllvm -wasm-disable-fix-irreducible-control-flow-pass \
        -x c -c - -o /dev/null >/dev/null 2>&1
}
if ! clang_ok; then
  sudo=""
  if [ "$(id -u)" != 0 ] && command -v sudo >/dev/null 2>&1; then sudo=sudo; fi
  if command -v dnf >/dev/null 2>&1; then
    for v in 22 21 20 19 18; do
      echo "build-app.sh: installing clang $v"
      if $sudo dnf install -y -q "clang$v" "llvm$v" "lld$v" >/dev/null 2>&1; then
        found=""
        for dir in "/usr/lib64/llvm$v/bin" "/usr/lib/llvm$v/bin" "/usr/lib/llvm-$v/bin"; do
          if [ -x "$dir/clang" ]; then found="$dir"; break; fi
        done
        if [ -z "$found" ] && command -v "clang-$v" >/dev/null 2>&1; then
          # only suffixed names (clang-18, wasm-ld-18): link the plain names
          found="$tools/llvm$v-bin"
          mkdir -p "$found"
          for tool in clang wasm-ld llvm-ar; do
            if command -v "$tool-$v" >/dev/null 2>&1; then ln -sf "$(command -v "$tool-$v")" "$found/$tool"; fi
          done
        fi
        if [ -n "$found" ]; then export PATH="$found:$PATH"; fi
        if clang_ok; then break; fi
      fi
    done
    if ! clang_ok; then
      echo "build-app.sh: no versioned clang worked; installing the default clang"
      $sudo dnf install -y -q clang llvm lld >/dev/null
    fi
  elif command -v yum >/dev/null 2>&1; then
    echo "build-app.sh: installing clang"
    $sudo yum install -y -q clang llvm lld >/dev/null
  elif command -v apt-get >/dev/null 2>&1; then
    echo "build-app.sh: installing clang"
    $sudo apt-get update -qq && $sudo apt-get install -y -qq clang llvm lld >/dev/null
  elif ! command -v clang >/dev/null 2>&1; then
    echo "build-app.sh: clang is missing and no package manager was found; install clang" >&2
    exit 1
  fi
  if ! clang_ok; then
    echo "build-app.sh: warning: $(clang --version | head -n 1) cannot turn off the pass that fixes irreducible control flow; the larger grammars may run out of memory" >&2
  fi
fi
echo "build-app.sh: using $(command -v clang): $(clang --version | head -n 1)"
# cc-rs archives the wasm objects; llvm-ar writes the symbol index wasm needs.
if command -v llvm-ar >/dev/null 2>&1; then
  export AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-llvm-ar}"
fi
export CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-clang}"

# ----- wasm-bindgen, the version the lock file pins ---------------------------
version="$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/[^0-9.]/, ""); print; exit }' "$repo/Cargo.lock")"
bindgen="$tools/wasm-bindgen-$version/wasm-bindgen"
if [ ! -x "$bindgen" ]; then
  # The program for this computer, and the checksum it must have. After a new
  # version in Cargo.lock, take the checksums from the .sha256sum files of the
  # wasm-bindgen release. Until then, cargo builds the tool from the source,
  # which takes some minutes longer.
  case "$version-$(uname -s)-$(uname -m)" in
    0.2.131-Linux-x86_64)
      triple=x86_64-unknown-linux-musl
      sha256=98086fb6ceb07d67906c476c7d1ea86fa1a0c6b8ccf5d1023acdaf7088fec862 ;;
    0.2.131-Linux-aarch64)
      triple=aarch64-unknown-linux-musl
      sha256=7fee020e871fe4dc66dbda572e7a12f3d7d8178e026f7f287802d0c44daf5b42 ;;
    0.2.131-Darwin-arm64)
      triple=aarch64-apple-darwin
      sha256=b3aa94863df5fda275ba85dd57b3efbe594adf3112d2c21b869d6621da964c0a ;;
    0.2.131-Darwin-x86_64)
      triple=x86_64-apple-darwin
      sha256=562673e35c0bb5932bcf1ee24596156ad6a4e061f6e8661aea9ad93751626dcf ;;
    *) triple= ;;
  esac
  mkdir -p "$tools/wasm-bindgen-$version"
  if [ -n "$triple" ]; then
    echo "build-app.sh: downloading wasm-bindgen $version"
    name="wasm-bindgen-$version-$triple"
    archive="$tools/$name.tar.gz"
    curl -sSfL --retry 5 -o "$archive" "https://github.com/rustwasm/wasm-bindgen/releases/download/$version/$name.tar.gz"
    if [ "$(sum < "$archive" | cut -c1-64)" != "$sha256" ]; then
      echo "build-app.sh: $name.tar.gz does not have the checksum written in this script" >&2
      rm -f "$archive"
      exit 1
    fi
    tar -xzf "$archive" -C "$tools/wasm-bindgen-$version" --strip-components=1 "$name/wasm-bindgen"
    rm -f "$archive"
  else
    echo "build-app.sh: building wasm-bindgen $version"
    cargo install wasm-bindgen-cli --version "$version" --locked --root "$tools/wasm-bindgen-$version/root"
    cp "$tools/wasm-bindgen-$version/root/bin/wasm-bindgen" "$bindgen"
  fi
fi

# ----- compile ----------------------------------------------------------------
cd "$repo"
# The C headers that the tree-sitter grammars need on a target without a C
# library (crates/nex-syntax/wasm/README.md).
export CFLAGS_wasm32_unknown_unknown="-I$repo/crates/nex-syntax/wasm/include"
# --emit-relocs and --no-demangle: for nex-split, below
cargo rustc --locked --profile web --target "$target" -p notepadex -- -C link-arg=--emit-relocs
linked="$repo/target/$target/web/notepadex.wasm"
"$bindgen" --target web --no-typescript --no-demangle --out-dir "$out" --out-name notepadex "$linked"

# ----- parts ------------------------------------------------------------------
# Leaves in notepadex_bg.wasm what the app needs to start, and moves the rest to
# parts/, which the app loads after that (docs/WEB_PARTS.md). Chrome runs the
# app to see what it needs. Without a Chrome (Vercel's build machine) the app
# stays in one piece.
rm -rf "$out/parts"
if node "$here/parts-profile.mjs" --has-chrome; then
  work="$(mktemp -d)"
  cargo run --locked --release -p nex-split -- instrument "$out/notepadex_bg.wasm" "$work/noting.wasm"
  node "$here/parts-profile.mjs" "$out" "$work/noting.wasm" "$work/profile"
  cargo run --locked --release -p nex-split -- split "$linked" "$out/notepadex_bg.wasm" "$work/profile" "$work/app.wasm" "$out/parts"
  mv "$work/app.wasm" "$out/notepadex_bg.wasm"
  rm -rf "$work"
  node "$here/parts-check.mjs" "$out"
else
  echo "build-app.sh: no Chrome found, so the web app stays in one piece" >&2
fi

# ----- grammars fetched on demand ---------------------------------------------
# C#, Swift, SQL, Ada and the other grammars that only the desktop program
# links in: the web app fetches each from grammars/ when a document first
# needs it (crates/nex-syntax/wasm/README.md). About a minute.
rm -rf "$out/grammars"
node "$repo/crates/nex-syntax/wasm/build-grammars.mjs" "$out/grammars"

# ----- language servers -------------------------------------------------------
# Web workers in lsp/, each fetched when a document of its language is first
# opened (crates/nex-lsp/web).
servers="$repo/crates/nex-lsp/web"
npm ci --prefix "$servers" --ignore-scripts --no-audit --no-fund --loglevel=error
rm -rf "$out/lsp"
node "$servers/build.mjs" "$out/lsp"

# ----- extensions -------------------------------------------------------------
# What runs the code of Zed extensions, fetched when an extension with code is
# first used (crates/nex-ext-host/web).
extensions="$repo/crates/nex-ext-host/web"
npm ci --prefix "$extensions" --ignore-scripts --no-audit --no-fund --loglevel=error
rm -rf "$out/ext"
node "$extensions/build.mjs" "$out/ext"

# ----- Help Book ---------------------------------------------------------------
# The program has the English pages; those of the other languages are in help/,
# each fetched when the book is first read in it (crates/notepadex/src/help).
rm -rf "$out/help"
node "$here/tools/help-pages.mjs" "$out/help"

# Smaller still when Binaryen is installed (optional).
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt -Os --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals \
    -o "$out/notepadex_bg.wasm.opt" "$out/notepadex_bg.wasm" &&
    mv "$out/notepadex_bg.wasm.opt" "$out/notepadex_bg.wasm"
fi

# ----- stamp ------------------------------------------------------------------
# The stamp changes when anything of the app changes; it names the service
# worker's cache and is the "?v=" of the files, so a new build replaces the
# stored copy.
cd "$out"
build="$(find . -type f ! -name sw.js ! -name index.html -print0 | sort -z | xargs -0 cat | cat - index.html sw.js | sum | cut -c1-12)"

assets='["./", "manifest.webmanifest"'
assets="$assets, \"notepadex.js?v=$build\", \"notepadex_bg.wasm?v=$build\", \"task-worker.js?v=$build\", \"plugin-worker.js?v=$build\", \"work.js?v=$build\", \"call.js?v=$build\""
while IFS= read -r f; do
  assets="$assets, \"${f#./}\""
done < <(find ./snippets ./icons ./parts -type f 2>/dev/null | sort)
assets="$assets]"

# Portable in-place edit (GNU and BSD sed differ).
stamp() {
  local file="$1"
  sed -e "s|__BUILD__|$build|g" -e "s|__ASSETS__|$assets|g" "$file" > "$file.tmp"
  mv "$file.tmp" "$file"
}
stamp index.html
# after the stamp, which is in one of the scripts the policy lists
node "$here/csp.mjs" index.html
stamp sw.js

# ----- plugins ----------------------------------------------------------------
# Runs two in Chrome: one that never comes back must not hold up the page.
if node "$here/parts-profile.mjs" --has-chrome; then node "$here/plugins-check.mjs" "$out"; fi

# ----- workers ----------------------------------------------------------------
# Long texts are parsed and searched in workers (static/app/work.js).
if node "$here/parts-profile.mjs" --has-chrome; then node "$here/work-check.mjs" "$out"; fi

echo "build-app.sh: web app $build in $out ($(du -h notepadex_bg.wasm | cut -f1) of WebAssembly)"
