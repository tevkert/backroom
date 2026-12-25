#!/usr/bin/env bash
# Cases for scripts/wire-contract.sh, each in its own scratch directory. Prints one line per failed
# case and exits 1 when any failed.
set -uo pipefail
cd "$(dirname "$0")/.."
script=scripts/wire-contract.sh
failed=0
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

# expect <name> <exit code> <text the output must contain> [env...] -- <command>
expect() {
  local name=$1 code=$2 text=$3
  shift 3
  local root=$scratch/$name
  mkdir -p "$root"
  setup_$name "$root"
  local output status
  output=$(env -u BACKROOM_WIRE_CONTRACT BACKROOM_WIRE_CONTRACT_ROOT="$root" "$@" bash "$script" check 2>&1)
  status=$?
  if [[ $status != "$code" || $output != *"$text"* ]]; then
    echo "FAIL $name: exit $status (wanted $code), output: $output"
    failed=1
  fi
}

setup_missing() { rm -rf "$1"; }
setup_empty_dir() { mkdir -p "$1/violations"; }
setup_empty_file() { mkdir -p "$1/violations"; : > "$1/violations/a-1.jsonl"; }
setup_one() { mkdir -p "$1/violations"; echo '{"path":"/x"}' > "$1/violations/a-1.jsonl"; }
setup_unterminated() { mkdir -p "$1/violations"; printf '{"path":"/x"}' > "$1/violations/a-1.jsonl"; }
setup_two_files() {
  mkdir -p "$1/violations"
  printf '{"path":"/x"}' > "$1/violations/a-1.jsonl"
  printf '{"path":"/y"}\n' > "$1/violations/b-2.jsonl"
}
setup_report_seen() { mkdir -p "$1/report"; echo '{"seen":{"route":"GET /schema"}}' > "$1/report/a-1.jsonl"; }
setup_report_violation() { mkdir -p "$1/report"; printf '{"violation":{"path":"/x"}}' > "$1/report/a-1.jsonl"; }
setup_env_set() { :; }

expect missing 0 "no violations"
expect empty_dir 0 "no violations"
expect empty_file 0 "no violations"
expect one 1 "1 violation(s)"
expect unterminated 1 "1 violation(s)"
expect two_files 1 "2 violation(s)"
expect report_seen 0 "no violations"
expect report_violation 1 "report mode recorded 1 violation(s)"
setup_env_set "$scratch/env_set"
mkdir -p "$scratch/env_set"
output=$(BACKROOM_WIRE_CONTRACT_ROOT="$scratch/env_set" BACKROOM_WIRE_CONTRACT=report bash "$script" check 2>&1)
status=$?
if [[ $status != 1 || $output != *"didn't enforce the contract"* ]]; then
  echo "FAIL env_set: exit $status, output: $output"
  failed=1
fi

# `clear` removes the whole directory, report files included.
mkdir -p "$scratch/clear/report" "$scratch/clear/violations"
echo '{}' > "$scratch/clear/report/a.jsonl"
BACKROOM_WIRE_CONTRACT_ROOT="$scratch/clear" bash "$script" clear
if [[ -e $scratch/clear ]]; then
  echo "FAIL clear: $scratch/clear is still there"
  failed=1
fi

# Bash 3.2 (macOS's) runs it: none of the builtins and expansions bash 4 added, outside comments.
if grep -nE '\b(mapfile|readarray|coproc)\b|declare -[aA]*A|\$\{[^}]*(,,|\^\^)|&>>|\|&' "$script" | grep -vE '^[0-9]+:[[:space:]]*#'; then
  echo "FAIL bash32: $script uses a bash 4 feature (above)"
  failed=1
fi

exit $failed
