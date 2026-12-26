#!/usr/bin/env bash
# Looks for packages with known vulnerabilities, and fails when there are any.
#
#   .github/scripts/scan-packages.sh rust   needs cargo-audit
#   .github/scripts/scan-packages.sh npm    needs npm
#
# On your own computer: cargo install cargo-audit --locked. The advisories in
# .cargo/audit.toml are left out, with the reasons.
set -uo pipefail
cd "$(dirname "$0")/../.."

# The results, also on the page of the workflow run.
summary="${GITHUB_STEP_SUMMARY:-/dev/null}"
failed=0

# scan <what> <command...>
scan() {
  local what="$1" out code
  shift
  out=$("$@" 2>&1)
  code=$?
  echo "== $what"
  echo "$out"
  if [ "$code" -eq 0 ]; then
    echo "- $what: no known vulnerabilities" >> "$summary"
  else
    failed=1
    if [ -n "${GITHUB_ACTIONS:-}" ]; then
      echo "::error::$what: known vulnerabilities, or the scan did not work"
    fi
    {
      echo "### $what"
      echo '```'
      echo "$out" | tail -c 50000
      echo '```'
    } >> "$summary"
  fi
}

case "${1:-}" in
  rust)
    fetch=()
    while read -r lock; do
      scan "$lock" cargo-audit audit --color never "${fetch[@]}" --file "$lock"
      # one download of the database is enough
      fetch=(--no-fetch)
    done < <(git ls-files 'Cargo.lock' '**/Cargo.lock')
    ;;
  npm)
    while read -r lock; do
      scan "$lock" npm audit --package-lock-only --prefix "$(dirname "$lock")"
    done < <(git ls-files 'package-lock.json' '**/package-lock.json')
    ;;
  *)
    echo "usage: $0 rust|npm" >&2
    exit 2
    ;;
esac
exit "$failed"
