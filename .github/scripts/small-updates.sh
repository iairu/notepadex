#!/usr/bin/env bash
# Makes the small updates of a release: patches that turn an installed older
# version into the packages of this one (crates/nex-patch), so that NotepadEX
# downloads only what changed.
#
#   .github/scripts/small-updates.sh <version> <folder with the packages> <folder for the patches>
#   .github/scripts/small-updates.sh --unpacked <package> <to>
#
# For each system whose packages are in the folder it writes a patch for each
# of the newest releases before <version>, and a list of them with a .sha256
# beside it:
#
#   NotepadEX-<version>-windows-x64.from-<older version>.patch
#   NotepadEX-<version>-windows-x64.patches.json
#
# The developer signs the .sha256 of the list as those of the packages
# (tools/sign-release.ps1). The list has the SHA-256 of each patch and of each
# package that it makes.
#
# The program in a package is compressed, and a small change makes another
# package of it. A patch therefore makes a package with the same content that
# is not compressed; --unpacked makes only that one, from the package of the
# release. The .AppImage is the installed program itself, which has to
# stay compressed: it has no small updates.
#
# Needs target/release/nex-patch (cargo build --release -p nex-patch
# --features make), gh with GH_TOKEN, and the Debian packages msitools, gcab,
# cabextract, zip, unzip and xz-utils.
set -euo pipefail

# How many releases get a patch, and how much of the package it may be, in
# percent, to be worth it.
releases="${NEX_SMALL_RELEASES:-5}"
worth=60

repo="${GITHUB_REPOSITORY:-iairu/notepadex}"
patcher="$(cd "$(dirname "$0")/../.." && pwd)/target/release/nex-patch"

unpacked() {
  local from to work
  from="$(realpath "$1")" to="$(realpath -m "$2")"
  work="$(mktemp -d)"
  case "$from" in
    *.msi) unpacked_msi "$from" "$to" "$work" ;;
    *.zip)
      mkdir "$work/files"
      unzip -q "$from" -d "$work/files"
      # in the same order; -X: no times or owners of this computer
      (cd "$work/files" && unzip -Z1 "$from" | zip -q -0 -X -y "$work/new.zip" -@)
      mv "$work/new.zip" "$to" ;;
    *.tar.gz)
      python3 -I -c '
import gzip, shutil, sys
with gzip.open(sys.argv[1]) as old, open(sys.argv[2], "wb") as f:
    with gzip.GzipFile("", "wb", 0, f, 0) as new:
        shutil.copyfileobj(old, new, 1 << 20)' "$from" "$to" ;;
    *.deb)
      dpkg-deb -R "$from" "$work/files"
      dpkg-deb --root-owner-group -Znone --build "$work/files" "$to" >/dev/null ;;
    *) echo "error: $from has no unpacked form" >&2; return 1 ;;
  esac
  rm -rf "$work"
}

# The same database with the same tables; only its cabinets are others.
unpacked_msi() {
  local from="$1" to="$2" work="$3" cab name names
  cp "$from" "$work/new.msi"
  for cab in $(msiinfo streams "$from" | grep '\.cab$'); do
    mkdir "$work/$cab.files"
    msiinfo extract "$from" "$cab" > "$work/$cab.old"
    cabextract -q -d "$work/$cab.files" "$work/$cab.old"
    # Windows Installer finds the files only in the order of the table. (gcab
    # lists a cabinet in another one when it has the same file twice.)
    mapfile -t names < <(msiinfo export "$from" File | tr -d '\r' | tail -n +4 |
      sort -t $'\t' -k 8,8n | cut -f 1 |
      while read -r name; do if [ -f "$work/$cab.files/$name" ]; then echo "$name"; fi; done)
    (cd "$work/$cab.files" && gcab -c -n "$work/$cab" "${names[@]}")
    diff <(printf '%s\n' "${names[@]}") <(gcab -t "$work/$cab")
    msibuild "$work/new.msi" -a "$cab" "$work/$cab"
  done
  # everything else has to be as it was (msiinfo writes the pictures and
  # programs in a table to the folder it runs in)
  mkdir "$work/a" "$work/b"
  for name in $(msiinfo tables "$from"); do
    if [ "$name" = _SummaryInformation ]; then continue; fi
    (cd "$work/a" && msiinfo export "$from" "$name" > "$name.table")
    (cd "$work/b" && msiinfo export "$work/new.msi" "$name" > "$name.table")
  done
  cmp <(msiinfo suminfo "$from") <(msiinfo suminfo "$work/new.msi")
  msiextract -C "$work/a" "$from" >/dev/null
  msiextract -C "$work/b" "$work/new.msi" >/dev/null
  diff -r "$work/a" "$work/b"
  mv "$work/new.msi" "$to"
}

if [ "${1:-}" = --unpacked ]; then
  unpacked "$2" "$3"
  exit
fi

version="${1:?usage: small-updates.sh <version> <packages> <out>}"
packages="$(realpath "${2:?usage: small-updates.sh <version> <packages> <out>}")"
mkdir -p "${3:?usage: small-updates.sh <version> <packages> <out>}"
out="$(realpath "$3")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The files of a version as they are installed, seen from the folder of the
# program. All of them have to be there however it was installed.
files_of() {
  local system="$1" package="$2" to="$3" all="$3.all" program
  mkdir -p "$all" "$to"
  case "$system" in
    windows-x64)
      msiextract -C "$all" "$package" >/dev/null
      program="$(find "$all" -name notepadex.exe)"
      mv "$program" "$(dirname "$program")/notepadex-terminal.exe" "$to/" 2>/dev/null || [ -f "$to/notepadex.exe" ] ;;
    linux-x64)
      tar -xzf "$package" -C "$all" --strip-components=1
      mv "$all/target/release/notepadex" "$to/" ;;
    macos-universal)
      unzip -q "$package" -d "$all"
      mv "$all/NotepadEX.app/Contents/MacOS" "$to/MacOS"
      mkdir "$to/Resources"
      mv "$all/NotepadEX.app/Contents/Resources/"names-* "$to/Resources/" 2>/dev/null || true ;;
  esac
  rm -rf "$all"
}

# The names above, in the order of the patch.
names_of() {
  case "$1" in
    windows-x64) echo notepadex.exe notepadex-terminal.exe ;;
    linux-x64) echo notepadex ;;
    macos-universal) echo notepadex ../Resources/names-aarch64 ../Resources/names-x86_64 ;;
  esac
}

older=$(gh api "repos/$repo/releases?per_page=100" --jq \
  '.[] | select(.draft or .prerelease | not) | .tag_name | ltrimstr("v")')
older=$(printf '%s\n' "$older" "$version" | sort -Vu |
  sed "/^${version//./\\.}\$/,\$d" | tail -n "$releases" | sort -Vr)

for system in windows-x64 linux-x64 macos-universal; do
  name="NotepadEX-$version-$system"
  case "$system" in
    windows-x64) main="$name.msi" also="$name.zip" ;;
    linux-x64) main="$name.tar.gz" also="notepadex_${version}_amd64.deb" ;;
    macos-universal) main="$name.zip" also= ;;
  esac
  if [ ! -f "$packages/$main" ]; then continue; fi
  echo "== $system =="
  dir="$work/$system"
  mkdir -p "$dir"
  files_of "$system" "$packages/$main" "$dir/new"
  sub=. && [ "$system" != macos-universal ] || sub=MacOS
  makes=()
  for p in "$main" $also; do
    # The signature covers the cabinets: the unpacked form would have none.
    if [[ "$p" == *.msi ]] && msiinfo streams "$packages/$p" | grep -q DigitalSignature; then
      echo "::warning::$p is signed for Windows, so there are no small updates for it."
      continue
    fi
    unpacked "$packages/$p" "$dir/$p"
    makes+=(package "$p" "$dir/$p")
  done
  size=$(stat -c %s "$packages/$main")

  make_one() {
    local old="$1" was args=() file ending="${main#"$name"}"
    was="$dir/$old"
    curl -fsSL --retry 5 -o "$was.package" \
      "https://github.com/$repo/releases/download/v$old/NotepadEX-$old-$system$ending" || return 0
    files_of "$system" "$was.package" "$was"
    for file in $(names_of "$system"); do
      if [ -f "$was/$sub/$file" ] && [ -f "$dir/new/$sub/$file" ]; then
        args+=(old "$file" "$was/$sub/$file" new "$file" "$dir/new/$sub/$file")
      fi
    done
    "$patcher" make "$dir/$name.from-$old.patch" "${args[@]}" "${makes[@]}"
    rm -rf "$was" "$was.package"
  }
  # Each takes up to 5 GB of memory.
  running=0
  for old in $older; do
    if [ "$running" -ge 2 ]; then wait -n; running=$((running - 1)); fi
    make_one "$old" &
    running=$((running + 1))
  done
  while [ "$running" -gt 0 ]; do wait -n; running=$((running - 1)); done

  made=()
  for old in $older; do
    patch="$dir/$name.from-$old.patch"
    if [ ! -f "$patch" ]; then continue; fi
    if [ $(($(stat -c %s "$patch") * 100)) -gt $((size * worth)) ]; then
      echo "The patch from $old is too big to be worth it."
      continue
    fi
    made+=("$patch")
  done
  if [ ${#made[@]} -eq 0 ]; then continue; fi
  "$patcher" list "${made[@]}" > "$out/$name.patches.json"
  mv "${made[@]}" "$out/"
  (cd "$out" && sha256sum "$name.patches.json" > "$name.patches.json.sha256")
done
ls -l "$out"
