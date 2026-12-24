#!/usr/bin/env bash
# Prints true when a branch has a build cache whose key starts with <prefix>,
# and false when it has none.
#
#   .github/scripts/has-cache.sh <branch> <prefix>
#
# The caches of a repository may take 10 GB together, and one is 2 to 3 GB. When
# every run saves its own, GitHub deletes them before anybody uses them. So a
# cache is saved only when this says that it is missing. The keys contain the
# date of the Rust version, so each new Rust starts new ones.
#
# Prints true when GitHub does not answer: a slow build is better than one more
# cache. Needs GH_TOKEN with actions: read.
set -euo pipefail

branch="${1:?usage: has-cache.sh <branch> <prefix>}"
prefix="${2:?usage: has-cache.sh <branch> <prefix>}"
count=$(gh api -X GET "repos/${GITHUB_REPOSITORY:?}/actions/caches" \
  -f ref="refs/heads/$branch" -f key="$prefix" --jq '.actions_caches | length') || count=1
if [ "$count" = 0 ]; then echo false; else echo true; fi
