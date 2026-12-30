#!/usr/bin/env bash
# Downloads the packages of a release for one system, and what GitHub signed
# about how they were built. For rebuild.yml; tools/sign-release.ps1 does the
# same with more checks.
#
#   .github/scripts/release-proof.sh <tag> <system> <git tree of the tag> <folder>
#
# Writes <folder>/packages/, <folder>/build.json and the profile, if there is one. Needs gh with GH_TOKEN.
set -euo pipefail

tag="${1:?}" system="${2:?}" tree="${3:?}" folder="${4:?}"
repo="${GITHUB_REPOSITORY:-iairu/notepadex}"
sbom="NotepadEX-${tag#v}-$system.sbom.json"
patterns=()
case "$system" in
  linux-x64) patterns=(--pattern "*-linux-x64.tar.gz" --pattern "*-linux-x64.AppImage" --pattern "*.deb") ;;
  windows-x64) patterns=(--pattern "*-windows-x64.zip" --pattern "*-windows-x64.msi") ;;
  *) echo "error: no $system here" >&2; exit 2 ;;
esac
mkdir -p "$folder/packages"
if ! gh release download "$tag" --repo "$repo" --dir "$folder" --pattern "$sbom"; then
  echo "error: $tag has no $sbom: it is from before releases said what they were built from" >&2
  exit 1
fi
gh release download "$tag" --repo "$repo" --dir "$folder/packages" "${patterns[@]}"
# what the program was optimized with (bench/train.py), if it was
gh release download "$tag" --repo "$repo" --dir "$folder" --pattern "*-$system.profile.xz" || true
gh attestation verify "$folder/$sbom" --repo "$repo" --limit 100 --deny-self-hosted-runners \
  --predicate-type https://www.notepadex.com/attestation/build/v1 --format json > "$folder/proofs.json"
# the statement about this code and exactly these packages
for file in "$folder"/packages/*; do
  sum=$(sha256sum "$file" | cut -d ' ' -f 1 | tr -d '\\')
  jq -e --arg tree "$tree" --arg sum "$sum" --arg system "$system" '
    [.[].verificationResult.statement
      | select(.predicate.tree == $tree and .predicate.systems[$system] != null)
      | select(any(.subject[]; .digest.sha256 == $sum)) | .predicate][0] // empty' \
    "$folder/proofs.json" > "$folder/build.json" ||
    { echo "error: $(basename "$file") was not built from the code of $tag" >&2; exit 1; }
done
jq . "$folder/build.json"
