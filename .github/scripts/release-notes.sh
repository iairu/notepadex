#!/usr/bin/env bash
# Prints the notes of a release: the list GitHub makes of the merged pull
# requests, then a thank you that names every contributor. A summary replaces
# the list later (.github/release-notes/README.md).
#
#   .github/scripts/release-notes.sh <tag> <commit>
#
# The contributors are the ones GitHub lists on
# https://github.com/<repository>/graphs/contributors, most commits first.
# Needs GH_TOKEN and GITHUB_REPOSITORY, and a token that may write contents
# (GitHub asks for that to make the list of changes).
set -euo pipefail

tag="${1:?usage: release-notes.sh <tag> <commit>}"
sha="${2:?usage: release-notes.sh <tag> <commit>}"

changes=$(gh api -X POST "repos/$GITHUB_REPOSITORY/releases/generate-notes" \
  -f tag_name="$tag" -f target_commitish="$sha" --jq .body)

# People are mentioned, so GitHub shows their pictures on the release. An app
# (dependabot) cannot be mentioned and gets a link.
names=$(gh api --paginate "repos/$GITHUB_REPOSITORY/contributors?per_page=100" \
  --jq '.[] | if .type == "Bot" then "[\(.login)](\(.html_url))" else "@\(.login)" end')
if [ -z "$names" ]; then
  echo "error: GitHub listed no contributors of $GITHUB_REPOSITORY" >&2
  exit 1
fi
# a, b and c
names=$(awk '{ n[NR] = $0 }
  END { for (i = 1; i <= NR; i++) printf "%s%s", n[i], i == NR ? "" : i == NR - 1 ? " and " : ", " }' <<<"$names")

# The summary keeps this line.
printf '%s\n\n## Thank you\n\nThank you to everyone who contributed to NotepadEX: %s.\n' "$changes" "$names"
