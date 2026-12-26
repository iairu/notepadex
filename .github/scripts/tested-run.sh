#!/usr/bin/env bash
# Finds the CI run that already checked exactly these files.
#
#   .github/scripts/tested-run.sh <git tree>
#
# When every job of ci.yml has passed, it leaves an artifact named
# tested-<git tree> with the version it gave its packages. Two commits with the
# same tree have the same files, so a merge into main that adds nothing to the
# pull request does not have to be built again.
#
# Prints "<run id> <version>", or nothing when there is no such run or GitHub
# does not answer: then the caller builds. Needs GH_TOKEN with actions: read.
#
# Anybody can open a pull request from a fork that uploads an artifact with any
# name, so only runs of ci.yml on this repository's own develop and main count.
set -euo pipefail

tree="${1:?usage: tested-run.sh <git tree>}"
repo="${GITHUB_REPOSITORY:?}"
name="tested-$tree"

runs=$(gh api "repos/$repo/actions/artifacts?name=$name&per_page=100" --jq '
  .artifacts[] | select(.expired | not) | .workflow_run
  | select(.head_repository_id == .repository_id)
  | select(.head_branch == "develop" or .head_branch == "main") | .id') || exit 0

for id in $runs; do
  ok=$(gh api "repos/$repo/actions/runs/$id" --jq '
    .path == ".github/workflows/ci.yml" and .conclusion == "success"
    and (.event == "pull_request" or .event == "push")') || continue
  [ "$ok" = true ] || continue
  dir=$(mktemp -d)
  gh run download "$id" --repo "$repo" --name "$name" --dir "$dir" >&2 || continue
  version=$(tr -d '\r\n' < "$dir/version")
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || continue
  echo "$id $version"
  exit 0
done
