#!/usr/bin/env bash
# Looks for packages with known vulnerabilities, and fails when there are any.
#
#   .github/scripts/scan-packages.sh rust   needs cargo-audit
#   .github/scripts/scan-packages.sh npm    needs npm
#   .github/scripts/scan-packages.sh reviews
#
# The last one looks whether every Rust package was reviewed or is listed as
# not reviewed (docs/PACKAGES.md). It downloads cargo-vet on Linux x64 when it
# is not installed.
#
# On your own computer: cargo install cargo-audit --locked. The advisories in
# .cargo/audit.toml are left out, with the reasons.
set -uo pipefail
cd "$(dirname "$0")/../.."

# The results, also on the page of the workflow run.
summary="${GITHUB_STEP_SUMMARY:-/dev/null}"
# What was wrong, for the issue of package-watch.yml (report-failure.py).
logs=target/logs
failed=0

# The vulnerable packages in what cargo-audit printed, a line for each. Those
# that are only unmaintained are warnings and do not fail.
vulnerable() {
  awk -F ': +' '
    function tell() {
      if (crate != "" && !warning) print crate " " version ": " title " (" id ") " solution
      crate = ""; warning = 0; solution = ""
    }
    $1 == "Crate" { tell(); crate = $2 }
    $1 == "Version" { version = $2 }
    $1 == "Warning" { warning = 1 }
    $1 == "Title" { title = substr($0, index($0, $2)) }
    $1 == "ID" { id = $2 }
    $1 == "Solution" { solution = $2 }
    END { tell() }'
}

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
    mkdir -p "$logs"
    {
      echo "$out"
      if echo "$out" | grep -q '^ID: '; then
        echo 'FAILED:'
        echo "$out" | vulnerable
      fi
    } > "$logs/$(echo "$what" | tr / -).log"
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
  reviews)
    if ! command -v cargo-vet >/dev/null; then
      version=0.10.5
      name=cargo-vet-x86_64-unknown-linux-gnu
      dir=$(mktemp -d)
      curl -fsSL --retry 5 -o "$dir/vet.txz" \
        "https://github.com/mozilla/cargo-vet/releases/download/v$version/$name.tar.xz" &&
        echo "b4f365ae6acf5f4600e3d4f39102e1ea01228e8b91690ca928324a0aadc267ae  $dir/vet.txz" | sha256sum -c &&
        tar -xJf "$dir/vet.txz" -C "$dir" --strip-components=1 "$name/cargo-vet" || exit 1
      PATH="$dir:$PATH"
    fi
    # --locked: with the reviews of others as they are in imports.lock
    if ! cargo vet --locked --no-minimize-exemptions 2>&1 | tee /tmp/vet.log; then
      echo "::error::A package is new or has another version, and nobody reviewed it. docs/PACKAGES.md says what to do."
      { echo '### Packages that nobody reviewed'; echo '```'; tail -c 50000 /tmp/vet.log; echo '```'; } >> "$summary"
      mkdir -p "$logs"
      cp /tmp/vet.log "$logs/reviews.log"
      exit 1
    fi
    echo "- $(tail -n 1 /tmp/vet.log)" >> "$summary"
    ;;
  npm)
    while read -r lock; do
      scan "$lock" npm audit --package-lock-only --prefix "$(dirname "$lock")"
    done < <(git ls-files 'package-lock.json' '**/package-lock.json')
    ;;
  *)
    echo "usage: $0 rust|npm|reviews" >&2
    exit 2
    ;;
esac
exit "$failed"
