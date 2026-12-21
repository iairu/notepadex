#!/usr/bin/env bash
# Installs a language server that NotepadEX leaves to its user, on an Ubuntu
# runner, for .github/workflows/language-servers.yml.
#
#   setup-language-server.sh <server>
set -euo pipefail

bin="$HOME/.local/bin"
mkdir -p "$bin"
echo "$bin" >> "${GITHUB_PATH:-/dev/null}"
work=$(mktemp -d)

# asset <owner/repo> <regular expression>: address of the newest one
asset() {
  curl -fsSL -H "Authorization: Bearer $GITHUB_TOKEN" \
    "https://api.github.com/repos/$1/releases?per_page=20" |
    jq -r --arg re "$2" \
      '[.[] | select(.prerelease | not) | .assets[] | select(.name | test($re))][0].browser_download_url'
}

apt_install() {
  sudo apt-get update -q
  sudo apt-get install -qy --no-install-recommends "$@"
}

# launcher <name> <command line...>
launcher() {
  local name=$1
  shift
  printf '#!/bin/sh\nexec %s "$@"\n' "$*" > "$bin/$name"
  chmod +x "$bin/$name"
}

case "$1" in
  phpactor)
    curl -fsSL -o "$bin/phpactor" "$(asset phpactor/phpactor '^phpactor\.phar$')"
    chmod +x "$bin/phpactor"
    ;;
  sourcekit-lsp)
    # part of the Swift toolchain, which the runner has
    swift=$(readlink -f "$(command -v swift)")
    launcher sourcekit-lsp "$(dirname "$swift")/sourcekit-lsp"
    ;;
  haskell-language-server)
    ghcup install hls --set
    ghcup install ghc recommended --set
    echo "$HOME/.ghcup/bin" >> "$GITHUB_PATH"
    ;;
  erlang_ls)
    apt_install erlang rebar3 git
    git clone -q --depth 1 https://github.com/erlang-ls/erlang_ls "$work/els"
    make -C "$work/els"
    find "$work/els/_build" -name erlang_ls -type f -exec cp {} "$bin/" \;
    ;;
  ocamllsp)
    apt_install opam
    opam init --bare --disable-sandboxing -ny
    opam switch create lsp ocaml-base-compiler.5.2.1 -y
    opam install --switch lsp -y ocaml-lsp-server
    dir=$(opam var --switch lsp bin)
    echo "$dir" >> "$GITHUB_PATH"
    ;;
  r-languageserver)
    apt_install r-base-core libcurl4 libxml2 libssl3
    sudo Rscript -e 'options(HTTPUserAgent = sprintf("R/%s R (%s)", getRversion(), paste(getRversion(), R.version$platform, R.version$arch, R.version$os))); install.packages("languageserver", repos = "https://packagemanager.posit.co/cran/__linux__/noble/latest")'
    ;;
  godot)
    curl -fsSL -o "$work/godot.zip" "$(asset godotengine/godot '^Godot_v4.*-stable_linux\.x86_64\.zip$')"
    unzip -q "$work/godot.zip" -d "$work"
    # the editor serves the project it has open
    project="${TMPDIR:-/tmp}/nex-lsp-check/projects/godot"
    mkdir -p "$project"
    printf 'config_version=5\n\n[application]\nconfig/name="demo"\n' > "$project/project.godot"
    nohup "$work"/Godot_v4* --headless --editor --path "$project" > "$work/godot.log" 2>&1 &
    for _ in $(seq 60); do
      if (exec 3<> /dev/tcp/127.0.0.1/6005) 2> /dev/null; then exit 0; fi
      sleep 1
    done
    cat "$work/godot.log"
    exit 1
    ;;
  pasls)
    apt_install fpc lazarus lcl-units git
    git clone -q --depth 1 https://github.com/genericptr/pascal-language-server "$work/pasls"
    cd "$work/pasls/src"
    git submodule update --init --recursive || true
    for package in $(find .. -name '*.lpk'); do lazbuild --add-package-link "$package"; done
    lazbuild "$(find .. -name 'pasls.lpi' | head -1)"
    find .. -name pasls -type f -perm -u+x -exec cp {} "$bin/" \;
    ;;
  raku-navigator)
    apt_install raku git
    git clone -q --depth 1 https://github.com/bscan/RakuNavigator "$work/raku"
    cd "$work/raku"
    npm install --no-fund --no-audit
    (cd server && npm install --no-fund --no-audit && npx tsc -b || npx tsc -p .)
    main=$(find "$PWD/server/out" -name server.js | head -1)
    launcher raku-navigator node "$main"
    ;;
  racket-langserver)
    apt_install racket
    raco pkg install --auto --batch racket-langserver
    ;;
  cobol-lsp)
    curl -fsSL -o "$work/cobol.zip" "$(asset eclipse-che4z/che-che4z-lsp-for-cobol 'cobol-language-support.*\.vsix$')"
    unzip -q "$work/cobol.zip" -d "$work/cobol"
    jar=$(find "$work/cobol" -name 'server.jar' | head -1)
    launcher cobol-language-support java -Dline.separator='"$(printf "\\r\\n")"' -jar "$jar" pipeEnabled
    ;;
  dart)
    curl -fsSL -o "$work/dart.zip" https://storage.googleapis.com/dart-archive/channels/stable/release/latest/sdk/dartsdk-linux-x64-release.zip
    unzip -q "$work/dart.zip" -d "$HOME"
    echo "$HOME/dart-sdk/bin" >> "$GITHUB_PATH"
    ;;
  *)
    echo "no recipe for $1" >&2
    exit 1
    ;;
esac
