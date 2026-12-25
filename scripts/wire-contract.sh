#!/usr/bin/env bash
# The wire contract's violation files, which every test process appends to when a reply breaks the
# contract (even in a test that never looks at the reply's status):
#   scripts/wire-contract.sh clear   before a test run: removes everything a run left behind
#   scripts/wire-contract.sh check   after it: fails, listing them, when there are any
#   scripts/wire-contract.sh shapes  after a run with BACKROOM_WIRE_SHAPES=1: prints every recorded
#                                    reply shape (test, route, status, keys and types), sorted and
#                                    de-duplicated, to compare with another run's
# `check` also fails when the run may not have enforced the contract at all: when
# BACKROOM_WIRE_CONTRACT is set (report mode only records), or when report mode recorded a
# violation. BACKROOM_WIRE_CONTRACT_ROOT moves the directory, for this script's own test.
set -euo pipefail
cd "$(dirname "$0")/.."
root=${BACKROOM_WIRE_CONTRACT_ROOT:-target/wire-contract}
dir=$root/violations
report=$root/report

# The non-empty `*.jsonl` files under $1, one per line.
files_in() {
  if [[ -d $1 ]]; then
    find "$1" -maxdepth 1 -name '*.jsonl' -size +0 | sort
  fi
}

# How many lines of those files match $2 (awk counts a last line without a newline too).
count_in() {
  local files=() file
  # A read loop, not `mapfile`: macOS ships bash 3.2, which has no `mapfile`.
  while IFS= read -r file; do
    files+=("$file")
  done < <(files_in "$1")
  if (( ${#files[@]} == 0 )); then
    echo 0
  else
    awk -v pattern="$2" '$0 ~ pattern { n++ } END { print n + 0 }' "${files[@]}"
  fi
}

case ${1:-} in
  clear)
    rm -rf "$root"
    ;;
  check)
    if [[ -n ${BACKROOM_WIRE_CONTRACT:-} ]]; then
      echo "wire contract: BACKROOM_WIRE_CONTRACT is \`$BACKROOM_WIRE_CONTRACT\`, so the run didn't enforce the contract; unset it and run again" >&2
      exit 1
    fi
    count=$(count_in "$dir" '.')
    if (( count > 0 )); then
      echo "wire contract: $count violation(s), in $dir:" >&2
      { files_in "$dir" | while read -r file; do cat "$file"; echo; done | head -c 20000 >&2; } || true
      exit 1
    fi
    reported=$(count_in "$report" '^\{"violation"')
    if (( reported > 0 )); then
      echo "wire contract: report mode recorded $reported violation(s) in $report; a run with BACKROOM_WIRE_CONTRACT=report doesn't enforce the contract" >&2
      exit 1
    fi
    echo "wire contract: no violations"
    ;;
  shapes)
    files=()
    while IFS= read -r file; do
      files+=("$file")
    done < <(files_in "$root/shapes")
    if (( ${#files[@]} == 0 )); then
      echo "wire contract: no shapes in $root/shapes; run the tests with BACKROOM_WIRE_SHAPES=1" >&2
      exit 1
    fi
    LC_ALL=C sort -u "${files[@]}"
    ;;
  *)
    echo "usage: scripts/wire-contract.sh clear|check|shapes" >&2
    exit 2
    ;;
esac
